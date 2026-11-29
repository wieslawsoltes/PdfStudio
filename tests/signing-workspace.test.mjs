import test from 'node:test';
import assert from 'node:assert/strict';
import { SigningWorkspace } from '../web/lib/signing-workspace.js';

const bytes = new TextEncoder().encode('%PDF-1.7\nfixture\n%%EOF');
async function setup() {
  const state = {
    accountId: 'account-one',
    connected: true,
    sent: [],
    downloads: [],
    envelopes: [
      { envelopeId: 'envelope-one', emailSubject: 'Review this agreement', status: 'created' },
    ],
    recipients: {
      signers: [
        {
          recipientId: '1',
          name: 'Reviewed Signer',
          email: 'signer@example.test',
          routingOrder: '1',
          status: 'created',
        },
      ],
    },
  };
  const client = {
    snapshot: () => ({
      accountId: state.accountId,
      connected: state.connected,
      environment: 'demo',
    }),
    configure: () => {
      state.accountId = null;
      state.connected = false;
    },
    connect: async () => {
      state.accountId = 'account-one';
      state.connected = true;
    },
    disconnect: () => {
      state.accountId = null;
      state.connected = false;
    },
    selectAccount: (id) => {
      state.accountId = id;
      state.envelopes = [];
    },
    listEnvelopes: async () => ({ envelopes: structuredClone(state.envelopes) }),
    getEnvelope: async (id) =>
      structuredClone(state.envelopes.find((item) => item.envelopeId === id)),
    listRecipients: async () => structuredClone(state.recipients),
    sendDraft: async (id) => {
      state.sent.push(id);
      state.envelopes.find((item) => item.envelopeId === id).status = 'sent';
    },
    createDraft: async (definition) => {
      state.created = definition;
      return { envelopeId: 'new-draft', status: 'created' };
    },
    downloadDocument: async (id, documentId) => {
      state.downloads.push({ id, documentId });
      return { bytes, contentType: 'application/pdf', filename: 'Agreement.pdf' };
    },
  };
  const published = [],
    files = [];
  const studio = {
    document: { title: 'Current PDF' },
    publish: () => published.push(1),
    createPdf: async () => ({
      blob: new Blob([bytes], { type: 'application/pdf' }),
      name: 'Current.pdf',
    }),
  };
  const workspace = new SigningWorkspace(studio, {
    client,
    downloadImpl: (blob, name) => files.push({ blob, name }),
  });
  await workspace.refresh();
  await workspace.action('signing-select', { id: 'envelope-one' });
  const reviewed = () => ({
    id: workspace.selectedEnvelopeId,
    reviewedSubject: workspace.envelopes.find(
      (item) => item.envelopeId === workspace.selectedEnvelopeId,
    )?.subject,
    reviewedRecipients: structuredClone(workspace.selectedRecipients),
  });
  return { state, client, studio, workspace, reviewed, published, files };
}

test('send requires an existing draft and current recipient/subject review', async () => {
  const { workspace, state, reviewed } = await setup();
  await assert.rejects(workspace.action('signing-send'), /Review the current/);
  assert.deepEqual(state.sent, []);
  const acknowledged = reviewed();
  state.recipients.signers[0].email = 'changed@example.test';
  await assert.rejects(workspace.action('signing-send', acknowledged), /Review the current/);
  assert.deepEqual(state.sent, []);
  assert.equal(workspace.selectedRecipients[0].email, 'changed@example.test');
  const staleSubject = reviewed();
  state.envelopes[0].emailSubject = 'Changed subject';
  await assert.rejects(workspace.action('signing-send', staleSubject), /Review the current/);
  assert.equal(workspace.envelopes[0].subject, 'Changed subject');
  await workspace.action('signing-send', reviewed());
  assert.deepEqual(state.sent, ['envelope-one']);
  await assert.rejects(workspace.action('signing-send', reviewed()), /Only a saved draft/);
  assert.equal(state.sent.length, 1);
});

test('switching remote recipients to embedded identities invalidates prior review', async () => {
  const { workspace, state, reviewed } = await setup();
  const acknowledged = reviewed();
  state.recipients.signers[0].clientUserId = 'different-embedded-user';
  await assert.rejects(workspace.action('signing-send', acknowledged), /Review the current/);
  assert.deepEqual(state.sent, []);
});

test('a send acknowledgement cannot be reused for a different selected envelope', async () => {
  const { workspace, state, reviewed } = await setup();
  const acknowledgement = reviewed();
  state.envelopes.push({ ...state.envelopes[0], envelopeId: 'another-envelope' });
  await workspace.refresh();
  await workspace.action('signing-select', { id: 'another-envelope' });
  await assert.rejects(
    workspace.action('signing-send', acknowledgement),
    /reviewed envelope changed/,
  );
  assert.deepEqual(state.sent, []);
});

test('account and configuration changes reset envelope and recipient state', async () => {
  const { workspace } = await setup();
  await workspace.action('signing-account', { id: 'account-two' });
  assert.equal(workspace.selectedEnvelopeId, '');
  assert.deepEqual(workspace.selectedRecipients, []);
  assert.deepEqual(workspace.envelopes, []);
  assert.throws(() => workspace.selected(), /current account/);
  workspace.envelopes = [{ envelopeId: 'stale' }];
  workspace.selectedEnvelopeId = 'stale';
  workspace.selectedRecipients = [{ name: 'Stale' }];
  workspace.draft.clientId = 'new-client';
  await workspace.action('signing-configure');
  assert.deepEqual(workspace.envelopes, []);
  assert.deepEqual(workspace.selectedRecipients, []);
});

test('refresh clears envelopes removed from the account', async () => {
  const { workspace, state } = await setup();
  state.envelopes = [];
  await workspace.refresh();
  assert.equal(workspace.selectedEnvelopeId, '');
  assert.deepEqual(workspace.selectedRecipients, []);
  await assert.rejects(workspace.action('signing-download'), /current account/);
});

test('account change during recipient recheck prevents a pending send', async () => {
  const { workspace, state, client, reviewed } = await setup();
  let resolveRecipients;
  const pendingRecipients = new Promise((resolve) => {
    resolveRecipients = resolve;
  });
  client.listRecipients = () => pendingRecipients;
  const sending = workspace.action('signing-send', reviewed());
  const rejected = assert.rejects(sending, /account or selected envelope changed/);
  await Promise.resolve();
  await workspace.action('signing-account', { id: 'account-two' });
  resolveRecipients(state.recipients);
  await rejected;
  assert.deepEqual(state.sent, []);
  assert.deepEqual(workspace.selectedRecipients, []);
});

test('a late list response cannot restore a disconnected account', async () => {
  const { workspace, client } = await setup();
  let resolveList;
  client.listEnvelopes = () =>
    new Promise((resolve) => {
      resolveList = resolve;
    });
  const refresh = workspace.refresh();
  await workspace.action('signing-disconnect');
  resolveList({ envelopes: [{ envelopeId: 'late', emailSubject: 'Stale', status: 'created' }] });
  await refresh;
  assert.deepEqual(workspace.envelopes, []);
  assert.equal(workspace.selectedEnvelopeId, '');
});

test('draft creation exports the current PDF but never sends; delayed search indexing is handled', async () => {
  const { workspace, state } = await setup();
  workspace.draft.recipientName = 'New signer';
  workspace.draft.recipientEmail = 'new@example.test';
  await workspace.action('signing-draft');
  assert.equal(state.created.status, 'created');
  assert.equal(state.created.documents[0].documentBase64, Buffer.from(bytes).toString('base64'));
  assert.deepEqual(state.sent, []);
  assert.equal(workspace.selectedEnvelopeId, 'new-draft');
  assert.ok(workspace.envelopes.some((item) => item.envelopeId === 'new-draft'));
});

test('account changes during PDF export cannot upload a draft to the new account', async () => {
  const { workspace, state, studio } = await setup();
  workspace.draft.recipientName = 'New signer';
  workspace.draft.recipientEmail = 'new@example.test';
  let finishExport;
  studio.createPdf = () =>
    new Promise((resolve) => {
      finishExport = resolve;
    });
  const creating = workspace.action('signing-draft');
  const rejected = assert.rejects(creating, /account changed while preparing/);
  await workspace.action('signing-account', { id: 'another-account' });
  finishExport({ blob: new Blob([bytes]), name: 'Agreement.pdf' });
  await rejected;
  assert.equal(state.created, undefined);
});

test('download and certificate actions unwrap byte responses without corrupting PDFs', async () => {
  const { workspace, state, files } = await setup();
  await workspace.action('signing-download');
  await workspace.action('signing-certificate');
  assert.deepEqual(state.downloads, [
    { id: 'envelope-one', documentId: 'combined' },
    { id: 'envelope-one', documentId: 'certificate' },
  ]);
  assert.equal(files[0].name, 'envelope-one.pdf');
  assert.equal(files[1].name, 'envelope-one-certificate.pdf');
  for (const file of files) {
    assert.equal(file.blob.type, 'application/pdf');
    assert.deepEqual(new Uint8Array(await file.blob.arrayBuffer()), bytes);
  }
});
