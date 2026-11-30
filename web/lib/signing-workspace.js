import { DocuSignClient, envelopeFromPdf } from './docusign.js';
import { download, safeFilename } from './storage.js';
import { SigningComposer, validateSigningRecipients } from './signing-composer.js';
import { SigningOperations } from './signing-operations.js';

const recipientSummary = (recipients) =>
  Object.entries(recipients)
    .filter(([, entries]) => Array.isArray(entries))
    .flatMap(([role, entries]) =>
      entries.map((recipient) => ({
        recipientId: String(recipient.recipientId || ''),
        name: recipient.name || recipient.signerName || recipient.hostName || '',
        email: recipient.email || recipient.hostEmail || '',
        clientUserId: String(recipient.clientUserId || ''),
        deliveryMethod: recipient.deliveryMethod || '',
        role,
        status: recipient.status || '',
        routingOrder: String(recipient.routingOrder || ''),
        tabs: structuredClone(recipient.tabs || {}),
      })),
    );
// The native bridge serializes serde_json maps in a different key order from
// provider JSON. Compare semantic field data, never object insertion order.
const canonical = (value) => {
  if (Array.isArray(value)) return value.map(canonical);
  if (value && typeof value === 'object')
    return Object.fromEntries(
      Object.keys(value)
        .sort()
        .map((key) => [key, canonical(value[key])]),
    );
  return value;
};
const tabReview = (tabs) =>
  Object.fromEntries(
    Object.entries(tabs || {}).map(([kind, entries]) => [
      kind,
      Array.isArray(entries)
        ? entries.map(canonical).sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b)))
        : canonical(entries),
    ]),
  );
const reviewKey = (recipients) =>
  JSON.stringify(
    recipients
      .map(
        ({
          recipientId = '',
          name,
          email,
          role,
          routingOrder,
          clientUserId = '',
          deliveryMethod = '',
          tabs = {},
        }) =>
          canonical({
            recipientId,
            name,
            email,
            role,
            routingOrder,
            clientUserId,
            deliveryMethod,
            tabs: tabReview(tabs),
          }),
      )
      .sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b))),
  );

/** Application workflow over the reusable DocuSign client. Recipient data and
 * access tokens are never serialized into Pdf Studio projects or recovery. */
export class SigningWorkspace {
  constructor(studio, { client, downloadImpl = download } = {}) {
    this.studio = studio;
    this.client = client || new DocuSignClient({ onChange: () => studio.publish() });
    this.download = downloadImpl;
    this.operations = new SigningOperations({
      client: this.client,
      downloadImpl,
      onChange: () => studio.publish(),
    });
    this.generation = 0;
    this.composer = new SigningComposer();
    this.reviewGeneration = 0;
    this.refreshGeneration = 0;
    this.draft = {
      clientId: '',
      environment: 'demo',
      recipientName: '',
      recipientEmail: '',
      subject: '',
      message: '',
      voidReason: '',
    };
    this.envelopes = [];
    this.selectedEnvelopeId = '';
    this.selectedRecipients = [];
    this.status = '';
    let saved;
    try {
      saved = JSON.parse(globalThis.localStorage?.getItem('pdf-studio-docusign-config') || 'null');
    } catch {}
    try {
      const config = globalThis.pdfStudioDocuSignConfig || saved || this.client.configuration?.();
      if (config?.clientId) {
        this.client.configure(config);
        this.draft.clientId = config.clientId;
        this.draft.environment = config.environment || 'demo';
      }
    } catch {}
  }
  snapshot() {
    return {
      ...this.client.snapshot(),
      clientId: this.draft.clientId,
      draft: { ...this.draft },
      composer: this.composer.snapshot({ pageCount: this.studio.document.pages?.length }),
      envelopes: this.envelopes,
      selectedEnvelopeId: this.selectedEnvelopeId,
      selectedRecipients: this.selectedRecipients,
      status: this.status,
      operations: this.operations.snapshot(),
    };
  }
  option(key, value) {
    if (!Object.hasOwn(this.draft, key)) throw new Error('Unknown signing option.');
    this.draft[key] = String(value).slice(0, 10000);
    // Retain the original embedding API for a single initial signer.
    if (key === 'recipientName' || key === 'recipientEmail')
      this.composer.updateRecipient(
        this.composer.recipients[0].recipientId,
        key === 'recipientName' ? 'name' : 'email',
        this.draft[key],
      );
    this.studio.publish();
  }
  compose(command) {
    switch (command.type) {
      case 'signing-recipient-add':
        this.composer.addRecipient();
        break;
      case 'signing-recipient-select':
        this.composer.selectRecipient(command.id);
        break;
      case 'signing-recipient-option':
        this.composer.updateRecipient(command.id, command.key, command.value);
        break;
      case 'signing-recipient-remove':
        this.composer.removeRecipient(command.id);
        break;
      case 'signing-field-add':
        this.composer.addField(
          Math.max(
            1,
            (this.studio.document.pages || []).findIndex(
              (page) => page.id === this.studio.selectedId,
            ) + 1,
          ),
        );
        break;
      case 'signing-field-select':
        this.composer.selectField(command.id);
        break;
      case 'signing-field-option':
        this.composer.updateField(command.recipientId, command.id, command.key, command.value);
        break;
      case 'signing-field-remove':
        this.composer.removeField(command.recipientId, command.id);
        break;
      default:
        throw new Error('Unknown agreement composition command.');
    }
    this.draft.recipientName = this.composer.recipients[0].name;
    this.draft.recipientEmail = this.composer.recipients[0].email;
    this.studio.publish();
  }
  async refresh() {
    const generation = this.generation,
      request = ++this.refreshGeneration,
      accountId = this.client.snapshot().accountId;
    const result = await this.client.listEnvelopes({ count: 50 });
    if (
      request !== this.refreshGeneration ||
      generation !== this.generation ||
      accountId !== this.client.snapshot().accountId
    )
      return result;
    this.envelopes = (result.envelopes || []).map((envelope) => ({
      envelopeId: envelope.envelopeId,
      subject: envelope.emailSubject || '(Untitled)',
      status: envelope.status,
      updated: envelope.lastModifiedDateTime || envelope.createdDateTime || '',
    }));
    this.status = `${this.envelopes.length} recent envelopes`;
    if (
      this.selectedEnvelopeId &&
      this.envelopes.some((e) => e.envelopeId === this.selectedEnvelopeId)
    )
      await this.review(this.selectedEnvelopeId);
    else {
      this.selectedEnvelopeId = '';
      this.selectedRecipients = [];
    }
    this.studio.publish();
    return result;
  }
  selected() {
    if (
      !this.selectedEnvelopeId ||
      !this.envelopes.some((envelope) => envelope.envelopeId === this.selectedEnvelopeId)
    )
      throw new Error('Select an envelope from the current account first.');
    return this.selectedEnvelopeId;
  }
  resetAccountState() {
    this.operations.reset();
    this.generation++;
    this.reviewGeneration++;
    this.refreshGeneration++;
    this.envelopes = [];
    this.selectedEnvelopeId = '';
    this.selectedRecipients = [];
  }
  async review(id) {
    const generation = this.generation,
      request = ++this.reviewGeneration,
      accountId = this.client.snapshot().accountId;
    this.selectedEnvelopeId = id;
    this.selectedRecipients = [];
    this.studio.publish();
    const [envelope, recipients] = await Promise.all([
      this.client.getEnvelope(id),
      this.client.listRecipients(id, { query: { include_tabs: true } }),
    ]);
    if (
      id !== this.selectedEnvelopeId ||
      request !== this.reviewGeneration ||
      generation !== this.generation ||
      accountId !== this.client.snapshot().accountId
    )
      return;
    const row = this.envelopes.find((item) => item.envelopeId === id);
    if (row && envelope) {
      row.subject = envelope.emailSubject || '(Untitled)';
      row.status = envelope.status;
      row.updated = envelope.lastModifiedDateTime || envelope.createdDateTime || row.updated;
    }
    this.selectedRecipients = recipientSummary(recipients);
    this.studio.publish();
  }
  async action(type, command = {}, popup) {
    switch (type) {
      case 'signing-ops-option':
        return this.operations.option(command.key, command.value);
      case 'signing-ops-select':
        return this.operations.select(command.id);
      case 'signing-ops-parameter':
        return this.operations.parameter(command.location, command.name, command.value);
      case 'signing-ops-schema-insert':
        return this.operations.insertSchemaField(command.name);
      case 'signing-ops-file':
        return this.operations.pickFile();
      case 'signing-ops-file-remove':
        return this.operations.removeFile(command.id);
      case 'signing-ops-preview':
        return this.operations.preview();
      case 'signing-ops-cancel':
        return this.operations.cancel();
      case 'signing-ops-download':
        return this.operations.downloadResult();
      case 'signing-ops-clear':
        return this.operations.clearResult();
      case 'signing-ops-execute': {
        const writes = this.operations.snapshot().preview?.writes;
        try {
          return await this.operations.execute(command.id);
        } finally {
          // Service tools may change the selected envelope's recipients or
          // state. Existing review/send must reload its current provider data.
          if (writes) this.selectedRecipients = [];
          this.studio.publish();
        }
      }
      case 'signing-configure': {
        const config = {
          clientId: this.draft.clientId.trim(),
          environment: this.draft.environment,
        };
        this.client.configure(config);
        this.resetAccountState();
        try {
          localStorage.setItem('pdf-studio-docusign-config', JSON.stringify(config));
        } catch {}
        this.status = 'Application configured. Connect your DocuSign account.';
        break;
      }
      case 'signing-connect':
        this.resetAccountState();
        await this.client.connect();
        await this.refresh();
        break;
      case 'signing-disconnect':
        this.client.disconnect();
        this.resetAccountState();
        this.status = 'Disconnected';
        break;
      case 'signing-account':
        this.client.selectAccount(command.id);
        this.resetAccountState();
        await this.refresh();
        break;
      case 'signing-refresh':
        return this.refresh();
      case 'signing-select':
        if (!this.envelopes.some((item) => item.envelopeId === command.id))
          throw new Error('Select an envelope from this account.');
        await this.review(command.id);
        break;
      case 'signing-draft': {
        const generation = this.generation,
          accountId = this.client.snapshot().accountId;
        // Snapshot the agreement before async export. A concurrent change to the
        // composer cannot silently change whom this explicit draft action uploads.
        const recipients = structuredClone(this.composer.recipients);
        if (!recipients[0].name && this.draft.recipientName)
          recipients[0].name = this.draft.recipientName;
        if (!recipients[0].email && this.draft.recipientEmail)
          recipients[0].email = this.draft.recipientEmail;
        const subject = this.draft.subject || this.studio.document.title,
          message = this.draft.message,
          revision = this.composer.revision,
          pageCount = this.studio.document.pages?.length;
        validateSigningRecipients(recipients, { pageCount });
        const { blob, name } = await this.studio.createPdf();
        const envelope = envelopeFromPdf({
          bytes: new Uint8Array(await blob.arrayBuffer()),
          name,
          subject,
          message,
          recipients,
          pageCount,
        });
        if (generation !== this.generation || accountId !== this.client.snapshot().accountId)
          throw new Error(
            'The signing account changed while preparing the PDF. Create the draft again for the selected account.',
          );
        if (revision !== this.composer.revision)
          throw new Error(
            'The agreement recipients or fields changed while preparing the PDF. Review the agreement and create the draft again.',
          );
        const result = await this.client.createDraft(envelope);
        if (generation !== this.generation || accountId !== this.client.snapshot().accountId)
          throw new Error(
            'The signing account changed while creating the draft. Refresh its original account to find the result.',
          );
        this.selectedEnvelopeId = result.envelopeId;
        await this.refresh();
        // New drafts can precede the service's eventually consistent search index.
        if (!this.envelopes.some((item) => item.envelopeId === result.envelopeId))
          this.envelopes.unshift({
            envelopeId: result.envelopeId,
            subject: envelope.emailSubject,
            status: result.status || 'created',
            updated: result.statusDateTime || '',
          });
        await this.review(result.envelopeId);
        this.status = 'Draft created. Prepare the signing fields, then send when ready.';
        break;
      }
      case 'signing-prepare': {
        if (!popup) throw new Error('Allow popups to prepare signing fields.');
        const result = await this.client.createSenderView(this.selected(), {
          returnUrl: new URL('./', document.baseURI).href,
        });
        const url = new URL(result.url);
        if (url.protocol !== 'https:')
          throw new Error('The signing service returned an invalid view URL.');
        popup.opener = null;
        popup.location.replace(url.href);
        this.status = 'Signing preparation opened in a separate window.';
        break;
      }
      case 'signing-correct': {
        if (!popup) throw new Error('Allow popups to correct this envelope.');
        const result = await this.client.createCorrectView(this.selected(), {
          returnUrl: new URL('./', document.baseURI).href,
        });
        popup.opener = null;
        popup.location.replace(result.url);
        this.status =
          'Envelope correction opened in DocuSign. Refresh the envelope after finishing.';
        break;
      }
      case 'signing-send': {
        const id = this.selected();
        if (command.id !== id)
          throw new Error(
            'Review the current selected envelope before sending. The reviewed envelope changed.',
          );
        const generation = this.generation,
          accountId = this.client.snapshot().accountId;
        const current = await this.client.getEnvelope(id);
        if (current.status !== 'created')
          throw new Error('Only a saved draft can be sent from this action.');
        const recipients = recipientSummary(
          await this.client.listRecipients(id, { query: { include_tabs: true } }),
        );
        if (
          generation !== this.generation ||
          accountId !== this.client.snapshot().accountId ||
          id !== this.selectedEnvelopeId
        )
          throw new Error(
            'The signing account or selected envelope changed. Review the current envelope before sending.',
          );
        if (
          !Array.isArray(command.reviewedRecipients) ||
          !command.reviewedRecipients.length ||
          reviewKey(command.reviewedRecipients) !== reviewKey(recipients) ||
          command.reviewedSubject !== (current.emailSubject || '(Untitled)')
        ) {
          this.selectedRecipients = recipients;
          const row = this.envelopes.find((e) => e.envelopeId === id);
          if (row) row.subject = current.emailSubject || '(Untitled)';
          this.studio.publish();
          throw new Error(
            'Review the current envelope subject and recipients before sending. Its details may have changed.',
          );
        }
        await this.client.sendDraft(id);
        await this.refresh();
        this.status = 'Envelope sent';
        break;
      }
      case 'signing-download':
      case 'signing-certificate': {
        const id = this.selected(),
          certificate = type === 'signing-certificate';
        const result = await this.client.downloadDocument(
          id,
          certificate ? 'certificate' : 'combined',
        );
        this.download(
          new Blob([result.bytes], { type: result.contentType || 'application/pdf' }),
          `${safeFilename(id)}${certificate ? '-certificate' : ''}.pdf`,
        );
        this.status = certificate ? 'Downloaded completion certificate' : 'Downloaded envelope PDF';
        break;
      }
      case 'signing-resend':
        await this.client.resendEnvelope(this.selected());
        await this.refresh();
        break;
      case 'signing-void':
        if (!this.draft.voidReason.trim())
          throw new Error('Enter a reason before voiding an envelope.');
        await this.client.voidEnvelope(this.selected(), this.draft.voidReason.trim());
        await this.refresh();
        break;
      default:
        throw new Error('Unknown signing command.');
    }
    this.studio.publish();
  }
}

export function dispatchSigning(studio, command) {
  if (command.type.startsWith('signing-ops-') && command.type !== 'signing-ops-execute') {
    const guidanceOperation = studio.guidanceOperation ?? null;
    return studio.signing.action(command.type, command).catch((error) => {
      if (error?.name === 'AbortError' || error?.kind === 'cancelled') {
        if (guidanceOperation) guidanceOperation.cancelled = true;
      } else if (command.type === 'signing-ops-file') {
        // The upload editor already presents and clears its own file errors.
        // Preserve that behavior while reporting failure to the active guide.
        if (guidanceOperation) guidanceOperation.error = error?.message || String(error);
      } else studio.fail(error, guidanceOperation);
    });
  }
  if (command.type === 'signing-option') return studio.signing.option(command.key, command.value);
  if (command.type.startsWith('signing-recipient-') || command.type.startsWith('signing-field-'))
    return studio.signing.compose(command);
  // Open synchronously in the trusted click, before network operations consume
  // user activation. The adapter never navigates the document's own workspace.
  const popup = ['signing-prepare', 'signing-correct'].includes(command.type)
    ? globalThis.window?.open('about:blank', '_blank')
    : null;
  return studio.run('Working with DocuSign…', async () => {
    try {
      return await studio.signing.action(command.type, command, popup);
    } catch (error) {
      popup?.close();
      throw error;
    }
  });
}
