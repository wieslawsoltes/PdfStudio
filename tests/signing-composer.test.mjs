import test from 'node:test';
import assert from 'node:assert/strict';
import { SigningComposer, validateSigningField } from '../web/lib/signing-composer.js';
import { docuSignTabsFromFields, envelopeFromPdf } from '../web/lib/docusign.js';

const pdf = new TextEncoder().encode('%PDF-1.7\nfixture\n%%EOF');
function composer() {
  const result = new SigningComposer();
  result.updateRecipient('1', 'name', 'First Signer');
  result.updateRecipient('1', 'email', 'first@example.test');
  return result;
}

test('agreement composition retains stable recipient and field ownership across selection and removal', () => {
  const draft = composer(),
    first = draft.addField(2);
  const second = draft.addRecipient();
  draft.updateRecipient(second.recipientId, 'name', 'Second Signer');
  draft.updateRecipient(second.recipientId, 'email', 'second@example.test');
  const other = draft.addField(1);
  assert.notEqual(first.id, other.id);
  assert.throws(
    () => draft.updateField(second.recipientId, first.id, 'x', '20'),
    /assigned to this signer/,
  );
  draft.selectRecipient('1');
  assert.equal(draft.selectedFieldId, first.id);
  draft.removeRecipient('1');
  assert.equal(draft.selectedRecipientId, second.recipientId);
  assert.equal(draft.selectedFieldId, other.id);
  assert.throws(() => draft.removeRecipient(second.recipientId), /at least one/);
  const snapshot = draft.snapshot({ pageCount: 2 });
  snapshot.recipients[0].name = 'Mutated external copy';
  assert.equal(draft.selected().name, 'Second Signer');
});

test('parallel and sequential recipients keep roles, identities, and fields in a draft-only envelope', () => {
  const draft = composer();
  draft.addField(1);
  const second = draft.addRecipient();
  draft.updateRecipient(second.recipientId, 'name', 'Parallel Signer');
  draft.updateRecipient(second.recipientId, 'email', 'parallel@example.test');
  draft.updateRecipient(second.recipientId, 'routingOrder', '1');
  const copy = draft.addRecipient();
  draft.updateRecipient(copy.recipientId, 'name', 'Archive');
  draft.updateRecipient(copy.recipientId, 'email', 'archive@example.test');
  draft.updateRecipient(copy.recipientId, 'role', 'carbonCopy');
  draft.updateRecipient(copy.recipientId, 'routingOrder', '2');
  const definition = envelopeFromPdf({ bytes: pdf, recipients: draft.recipients, pageCount: 1 });
  assert.equal(definition.status, 'created');
  assert.deepEqual(
    definition.recipients.signers.map((signer) => signer.routingOrder),
    ['1', '1'],
  );
  assert.equal(definition.recipients.carbonCopies[0].email, 'archive@example.test');
  assert.equal(definition.recipients.carbonCopies[0].routingOrder, '2');
  assert.equal(definition.recipients.signers[0].tabs.signHereTabs[0].recipientId, '1');
  assert.equal(draft.recipients[0].fields.length, 1);
});

test('signature optionality and checkbox selection use their actual provider properties', () => {
  const draft = composer(),
    signature = draft.addField();
  draft.updateField('1', signature.id, 'required', false);
  const checkbox = draft.addField();
  draft.updateField('1', checkbox.id, 'kind', 'checkbox');
  draft.updateField('1', checkbox.id, 'value', 'true');
  draft.updateField('1', checkbox.id, 'width', '0.1');
  const date = draft.addField();
  draft.updateField('1', date.id, 'kind', 'dateSigned');
  const tabs = docuSignTabsFromFields(draft.selected().fields, { recipientId: '1', pageCount: 1 });
  assert.equal(tabs.signHereTabs[0].optional, 'true');
  assert.equal(tabs.signHereTabs[0].required, undefined);
  assert.equal(tabs.checkboxTabs[0].selected, 'true');
  assert.equal(tabs.checkboxTabs[0].value, undefined);
  assert.equal(tabs.checkboxTabs[0].required, 'true');
  assert.equal(tabs.checkboxTabs[0].width, '1');
  assert.equal(tabs.dateSignedTabs[0].required, undefined);
});

test('anchor placement uses physical units and does not silently ignore missing anchor text', () => {
  const draft = composer(),
    field = draft.addField();
  for (const [key, value] of Object.entries({
    placement: 'anchor',
    anchor: '/approval/',
    xOffset: '72',
    yOffset: '-18',
  }))
    draft.updateField('1', field.id, key, value);
  const [tab] = docuSignTabsFromFields([field], { recipientId: '1' }).signHereTabs;
  assert.equal(tab.anchorUnits, 'inches');
  assert.equal(tab.anchorXOffset, '1');
  assert.equal(tab.anchorYOffset, '-0.25');
  assert.equal(tab.anchorIgnoreIfNotPresent, 'false');
  assert.equal(tab.pageNumber, undefined);
});

test('invalid page placements, recipient identities, duplicate IDs and non-signer fields block draft creation', () => {
  const draft = composer(),
    field = draft.addField(2);
  assert.equal(draft.snapshot({ pageCount: 1 }).canCreate, false);
  assert.throws(
    () => envelopeFromPdf({ bytes: pdf, recipients: draft.recipients, pageCount: 1 }),
    /page 2/,
  );
  assert.throws(() => draft.updateRecipient('1', 'role', 'carbonCopy'), /Remove.*fields/);
  for (const [key, value] of [
    ['x', '-1'],
    ['width', '0'],
    ['y', 'NaN'],
    ['page', '1.5'],
  ])
    assert.throws(() => validateSigningField({ ...field, [key]: value }), /must be/);
  const valid = { ...draft.recipients[0], fields: [] };
  assert.throws(() => envelopeFromPdf({ bytes: pdf, recipients: [valid, valid] }), /unique ID/);
  assert.throws(
    () => envelopeFromPdf({ bytes: pdf, recipients: [{ ...valid, routingOrder: '0' }] }),
    /routing order/,
  );
  assert.throws(
    () => envelopeFromPdf({ bytes: pdf, recipients: [{ ...valid, role: 'carbonCopy' }] }),
    /at least one signer/,
  );
  assert.throws(
    () => envelopeFromPdf({ bytes: pdf, recipients: [{ ...valid, email: 'bad\n@example.test' }] }),
    /valid email/,
  );
});

test('changing a text field to an automatic or checkbox field clears incompatible initial values', () => {
  const draft = composer(),
    field = draft.addField();
  draft.updateField('1', field.id, 'kind', 'text');
  draft.updateField('1', field.id, 'value', 'prefilled text');
  draft.updateField('1', field.id, 'kind', 'checkbox');
  assert.equal(field.value, '');
  draft.updateField('1', field.id, 'value', 'true');
  draft.updateField('1', field.id, 'kind', 'signature');
  assert.equal(field.value, '');
  assert.equal(draft.snapshot({ pageCount: 1 }).canCreate, true);
});
