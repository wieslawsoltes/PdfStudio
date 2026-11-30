import test from 'node:test';
import assert from 'node:assert/strict';
import { compileCalculation, fieldOptions, calculationFromDraft } from '../web/lib/form-tools.js';
test('form arithmetic compiles precedence, Unicode field names and bounded functions to a typed AST', () => {
  const value = compileCalculation('round([Unit price] * quantité + tax / 2, 2)');
  assert.deepEqual(value, {
    op: 'round',
    value: {
      op: 'add',
      left: {
        op: 'multiply',
        left: { op: 'field', name: 'Unit price' },
        right: { op: 'field', name: 'quantité' },
      },
      right: {
        op: 'divide',
        left: { op: 'field', name: 'tax' },
        right: { op: 'number', value: 2 },
      },
    },
    digits: 2,
  });
  assert.equal(compileCalculation('1 - 2 - 3').left.op, 'subtract');
  assert.equal(compileCalculation('-sum(price, 2e2)').value.values[1].value, 200);
});
test('form arithmetic rejects scripts, unbounded nesting, malformed expressions and nonfinite numbers', () => {
  for (const text of [
    'alert(1)',
    'this.constructor()',
    '[x];fetch(1)',
    'sum()',
    'round(2,-1)',
    'round(2,13)',
    '1e999',
    '1 +',
    '[]',
    '[x',
    '1 2',
    '('.repeat(60) + '1' + ')'.repeat(60),
  ])
    assert.throws(() => compileCalculation(text), undefined, text);
});
test('field choices preserve distinct export values and display labels without accepting duplicate values', () => {
  assert.deepEqual(fieldOptions('one = First choice\ntwo = Second choice'), [
    { export: 'one', display: 'First choice' },
    { export: 'two', display: 'Second choice' },
  ]);
  for (const value of ['', 'x\nx', 'x =', '= y', 'a\u0000b'])
    assert.throws(() => fieldOptions(value));
});
test('calculation drafts require explicit inputs and decimal precision', () => {
  assert.deepEqual(
    calculationFromDraft(
      { formCalculationKind: 'sum', formInputs: 'a\nb', formPrecision: '2', formEmptyZero: true },
      'total',
    ),
    {
      field: 'total',
      expression: {
        op: 'sum',
        values: [
          { op: 'field', name: 'a' },
          { op: 'field', name: 'b' },
        ],
      },
      precision: 2,
      empty_as_zero: true,
    },
  );
  assert.throws(() =>
    calculationFromDraft(
      { formCalculationKind: 'sum', formInputs: '', formPrecision: '2' },
      'total',
    ),
  );
});
