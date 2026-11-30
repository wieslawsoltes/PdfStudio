import test from 'node:test';
import assert from 'node:assert/strict';
import {
  rendererAnnotationIds,
  withHiddenRenderAnnotations,
} from '../web/lib/pdf-annotation-render.js';
import { PdfRenderCache } from '../web/lib/pdf-render-cache.js';

function storage(entries = []) {
  const values = new Map(entries);
  return {
    values,
    getRawValue: (id) => values.get(id),
    setValue(id, value) {
      const previous = values.get(id);
      if (previous) Object.assign(previous, value);
      else values.set(id, value);
    },
    remove: (id) => values.delete(id),
  };
}

test('render masks accept exact indirect identities and leave direct/legacy identities for fallback', () => {
  assert.deepEqual(rendererAnnotationIds(['12 0 R', '41 2 R']), ['12R', '41R2']);
  assert.deepEqual(rendererAnnotationIds([]), []);
  for (const value of [
    'direct:1',
    'named-overlay',
    '<< /Subtype /Square >>',
    '12 0 R trailing',
    '9007199254740992 0 R',
  ])
    assert.equal(rendererAnnotationIds([value]), null);
});

test('failed rendering restores exact prior annotation values and removes temporary fields', async () => {
  const previous = { value: 'native field', noView: false },
    annotationStorage = storage([
      ['1R', previous],
      ['3R', { value: 'unmanaged' }],
    ]),
    pdf = { annotationStorage };
  await assert.rejects(
    withHiddenRenderAnnotations(pdf, ['1R', '2R', '2R'], async () => {
      assert.equal(annotationStorage.getRawValue('1R').noView, true);
      assert.equal(annotationStorage.getRawValue('2R').noPrint, true);
      throw new Error('Rendering cancelled');
    }),
    /Rendering cancelled/,
  );
  assert.deepEqual(
    [...annotationStorage.values],
    [
      ['3R', { value: 'unmanaged' }],
      ['1R', { value: 'native field', noView: false }],
    ],
  );
  assert.equal(annotationStorage.getRawValue('1R').noPrint, undefined);
  assert.equal(annotationStorage.getRawValue('1R'), previous);
  assert.deepEqual(previous, { value: 'native field', noView: false });
});

test('document leases isolate different annotation selections across concurrent project views', async () => {
  const cache = new PdfRenderCache(),
    annotationStorage = storage(),
    pdf = { annotationStorage },
    started = Promise.withResolvers(),
    proceed = Promise.withResolvers(),
    observed = [];
  const first = cache.with(
    'source',
    async () => ({ pdf }),
    ({ pdf }) =>
      withHiddenRenderAnnotations(pdf, ['1R'], async () => {
        started.resolve();
        await proceed.promise;
        observed.push([...annotationStorage.values.keys()]);
      }),
  );
  await started.promise;
  const second = cache.with(
    'source',
    () => {
      throw new Error('Unexpected second parse');
    },
    ({ pdf }) =>
      withHiddenRenderAnnotations(pdf, ['2R'], async () => {
        observed.push([...annotationStorage.values.keys()]);
      }),
  );
  proceed.resolve();
  await Promise.all([first, second]);
  assert.deepEqual(observed, [['1R'], ['2R']]);
  assert.equal(annotationStorage.values.size, 0);
  await cache.clear();
});
