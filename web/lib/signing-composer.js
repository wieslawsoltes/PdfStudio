/** Provider-neutral, in-memory agreement composition. No credentials, requests,
 * document content, or recipient identities are persisted by this module. */
export const SIGNING_ROLES = Object.freeze(['signer', 'carbonCopy', 'certifiedDelivery']);
export const SIGNING_FIELD_KINDS = Object.freeze([
  'signature',
  'initials',
  'dateSigned',
  'name',
  'email',
  'text',
  'checkbox',
  'company',
  'title',
]);

const fail = (message) => {
  throw new Error(message);
};
const text = (value) => String(value ?? '');
const number = (value, label, { positive = false, integer = false } = {}) => {
  const result = Number(value);
  if (
    text(value).trim() === '' ||
    !Number.isFinite(result) ||
    (positive ? result <= 0 : result < 0) ||
    (integer && !Number.isSafeInteger(result))
  )
    fail(
      `${label} must be a ${positive ? 'positive' : 'nonnegative'}${integer ? ' whole' : ' finite'} number.`,
    );
  return result;
};

/** Validate a field before provider conversion. Page coordinates use PDF points
 * (72 per inch), measured from the top-left of the exported document page. */
export function validateSigningField(field, { pageCount } = {}) {
  if (!field || !SIGNING_FIELD_KINDS.includes(field.kind))
    fail('Choose a supported signing field.');
  if (typeof field.required !== 'boolean')
    fail('A signing field needs a required/optional choice.');
  if ([...text(field.label)].length > 500)
    fail('A signing field label can contain at most 500 characters.');
  if (field.placement === 'page') {
    const page = number(field.page, 'Field page', { positive: true, integer: true });
    if (pageCount != null && page > pageCount)
      fail(`Signing field refers to page ${page}, but the PDF has ${pageCount} pages.`);
    number(field.x, 'Field X position');
    number(field.y, 'Field Y position');
    for (const key of ['width', 'height'])
      if (text(field[key]).trim() !== '') number(field[key], `Field ${key}`, { positive: true });
  } else if (field.placement === 'anchor') {
    if (!text(field.anchor).trim()) fail('Enter text that exists in the PDF for an anchor field.');
    for (const key of ['xOffset', 'yOffset'])
      if (text(field[key]).trim() === '' || !Number.isFinite(Number(field[key])))
        fail('Anchor offsets must be finite numbers in PDF points.');
  } else fail('Choose page coordinates or an anchor for the signing field.');
  if (
    field.kind === 'checkbox' &&
    text(field.value) &&
    !['true', 'false'].includes(text(field.value))
  )
    fail('A checkbox value must be true or false.');
  if (
    ['signature', 'initials', 'dateSigned', 'name', 'email'].includes(field.kind) &&
    text(field.value)
  )
    fail('Signatures and automatic identity/date fields obtain their value from the signer.');
  return field;
}

export function validateSigningRecipients(recipients, options = {}) {
  if (!Array.isArray(recipients) || !recipients.length) fail('Add at least one signing recipient.');
  const ids = new Set();
  let signers = 0;
  for (const recipient of recipients) {
    const id = text(recipient.recipientId).trim();
    if (!id || ids.has(id)) fail('Every recipient needs a unique ID.');
    ids.add(id);
    if (
      !text(recipient.name).trim() ||
      !/^[^\s@\u0000-\u001f\u007f]+@[^\s@\u0000-\u001f\u007f]+$/.test(text(recipient.email))
    )
      fail('Every recipient needs a name and valid email address.');
    if (!SIGNING_ROLES.includes(recipient.role)) fail('Choose a supported recipient role.');
    number(recipient.routingOrder, 'Recipient routing order', { positive: true, integer: true });
    const fields = recipient.fields || [];
    if (!Array.isArray(fields)) fail('Signing fields must be an array.');
    if (recipient.role === 'signer') signers++;
    else if (
      fields.length ||
      (recipient.tabs && Object.values(recipient.tabs).some((tabs) => tabs?.length))
    )
      fail(
        'Only signers can own signing fields. Remove the fields before changing this recipient’s role.',
      );
    for (const field of fields) validateSigningField(field, options);
  }
  if (!signers) fail('An agreement needs at least one signer.');
  return recipients;
}

export class SigningComposer {
  constructor() {
    this.nextRecipient = 1;
    this.nextField = 1;
    this.revision = 0;
    this.recipients = [];
    this.selectedRecipientId = '';
    this.selectedFieldId = '';
    this.addRecipient();
  }
  selected() {
    return this.recipients.find((recipient) => recipient.recipientId === this.selectedRecipientId);
  }
  recipient(id) {
    return (
      this.recipients.find((recipient) => recipient.recipientId === text(id)) ||
      fail('Select a recipient in this agreement.')
    );
  }
  addRecipient() {
    if (this.recipients.length >= 100) fail('This composer supports up to 100 recipients.');
    const recipient = {
      recipientId: String(this.nextRecipient++),
      name: '',
      email: '',
      role: 'signer',
      routingOrder: String(this.recipients.length + 1),
      fields: [],
    };
    this.recipients.push(recipient);
    this.selectedRecipientId = recipient.recipientId;
    this.selectedFieldId = '';
    this.revision++;
    return recipient;
  }
  selectRecipient(id) {
    this.selectedRecipientId = this.recipient(id).recipientId;
    this.selectedFieldId = this.selected().fields[0]?.id || '';
  }
  updateRecipient(id, key, value) {
    if (!['name', 'email', 'role', 'routingOrder'].includes(key)) fail('Unknown recipient option.');
    const recipient = this.recipient(id);
    if (key === 'role') {
      if (!SIGNING_ROLES.includes(value)) fail('Choose a supported recipient role.');
      if (value !== 'signer' && recipient.fields.length)
        fail('Remove this signer’s fields before changing their role.');
    }
    const next = text(value).slice(0, 1000);
    if (recipient[key] !== next) {
      recipient[key] = next;
      this.revision++;
    }
  }
  removeRecipient(id) {
    if (this.recipients.length === 1) fail('Keep at least one recipient in the agreement.');
    const recipient = this.recipient(id);
    this.recipients.splice(this.recipients.indexOf(recipient), 1);
    if (this.selectedRecipientId === recipient.recipientId)
      this.selectRecipient(this.recipients[0].recipientId);
    this.revision++;
  }
  addField(page = 1) {
    const recipient = this.selected();
    if (recipient.role !== 'signer') fail('Select a signer before adding a signing field.');
    if (this.recipients.reduce((count, item) => count + item.fields.length, 0) >= 1000)
      fail('This composer supports up to 1000 fields.');
    const field = {
      id: String(this.nextField++),
      kind: 'signature',
      label: '',
      required: true,
      placement: 'page',
      page: String(page),
      x: '72',
      y: '72',
      width: '',
      height: '',
      anchor: '',
      xOffset: '0',
      yOffset: '0',
      value: '',
    };
    recipient.fields.push(field);
    this.selectedFieldId = field.id;
    this.revision++;
    return field;
  }
  updateField(recipientId, id, key, value) {
    const field = this.recipient(recipientId).fields.find((item) => item.id === text(id));
    if (!field) fail('Select a field assigned to this signer.');
    if (!Object.hasOwn(field, key) || key === 'id') fail('Unknown signing field option.');
    if (key === 'kind' && !SIGNING_FIELD_KINDS.includes(value))
      fail('Choose a supported signing field.');
    if (key === 'placement' && !['page', 'anchor'].includes(value))
      fail('Choose page coordinates or an anchor.');
    if (key === 'required' && typeof value !== 'boolean')
      fail('Choose whether the field is required.');
    const next = key === 'required' ? value : text(value).slice(0, 10000);
    if (field[key] !== next) {
      field[key] = next;
      if (
        key === 'kind' &&
        (['signature', 'initials', 'dateSigned', 'name', 'email'].includes(next) ||
          (next === 'checkbox' && !['true', 'false'].includes(field.value)))
      )
        field.value = '';
      this.revision++;
    }
  }
  selectField(id) {
    const field = this.selected().fields.find((item) => item.id === text(id));
    if (!field) fail('Select a field assigned to this signer.');
    this.selectedFieldId = field.id;
  }
  removeField(recipientId, id) {
    const recipient = this.recipient(recipientId);
    const index = recipient.fields.findIndex((field) => field.id === text(id));
    if (index < 0) fail('Select a field assigned to this signer.');
    recipient.fields.splice(index, 1);
    if (this.selectedFieldId === text(id)) this.selectedFieldId = recipient.fields[0]?.id || '';
    this.revision++;
  }
  snapshot(options = {}) {
    let validation = '';
    try {
      validateSigningRecipients(this.recipients, options);
    } catch (error) {
      validation = error.message;
    }
    return {
      recipients: structuredClone(this.recipients),
      selectedRecipientId: this.selectedRecipientId,
      selectedFieldId: this.selectedFieldId,
      canCreate: !validation,
      validation,
      fieldCount: this.recipients.reduce((count, recipient) => count + recipient.fields.length, 0),
    };
  }
}
