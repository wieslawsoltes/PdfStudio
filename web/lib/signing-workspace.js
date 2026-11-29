import { DocuSignClient, envelopeFromPdf } from './docusign.js';
import { download, safeFilename } from './storage.js';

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
      })),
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
        }) => ({ recipientId, name, email, role, routingOrder, clientUserId, deliveryMethod }),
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
    this.generation = 0;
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
      envelopes: this.envelopes,
      selectedEnvelopeId: this.selectedEnvelopeId,
      selectedRecipients: this.selectedRecipients,
      status: this.status,
    };
  }
  option(key, value) {
    if (!Object.hasOwn(this.draft, key)) throw new Error('Unknown signing option.');
    this.draft[key] = String(value).slice(0, 10000);
    this.studio.publish();
  }
  async refresh() {
    const generation = this.generation,
      accountId = this.client.snapshot().accountId;
    const result = await this.client.listEnvelopes({ count: 50 });
    if (generation !== this.generation || accountId !== this.client.snapshot().accountId)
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
    this.generation++;
    this.envelopes = [];
    this.selectedEnvelopeId = '';
    this.selectedRecipients = [];
  }
  async review(id) {
    const generation = this.generation,
      accountId = this.client.snapshot().accountId;
    this.selectedEnvelopeId = id;
    this.selectedRecipients = [];
    this.studio.publish();
    const recipients = await this.client.listRecipients(id);
    if (
      id !== this.selectedEnvelopeId ||
      generation !== this.generation ||
      accountId !== this.client.snapshot().accountId
    )
      return;
    this.selectedRecipients = recipientSummary(recipients);
    this.studio.publish();
  }
  async action(type, command = {}, popup) {
    switch (type) {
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
        const { blob, name } = await this.studio.createPdf();
        const envelope = envelopeFromPdf({
          bytes: new Uint8Array(await blob.arrayBuffer()),
          name,
          subject: this.draft.subject || this.studio.document.title,
          message: this.draft.message,
          recipients: [{ name: this.draft.recipientName, email: this.draft.recipientEmail }],
        });
        if (generation !== this.generation || accountId !== this.client.snapshot().accountId)
          throw new Error(
            'The signing account changed while preparing the PDF. Create the draft again for the selected account.',
          );
        const result = await this.client.createDraft(envelope);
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
        const recipients = recipientSummary(await this.client.listRecipients(id));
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
  if (command.type === 'signing-option') return studio.signing.option(command.key, command.value);
  // Open synchronously in the trusted click, before network operations consume
  // user activation. The adapter never navigates the document's own workspace.
  const popup =
    command.type === 'signing-prepare' ? globalThis.window?.open('about:blank', '_blank') : null;
  return studio.run('Working with DocuSign…', async () => {
    try {
      return await studio.signing.action(command.type, command, popup);
    } catch (error) {
      popup?.close();
      throw error;
    }
  });
}
