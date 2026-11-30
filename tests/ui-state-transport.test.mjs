import test from 'node:test';
import assert from 'node:assert/strict';
import { UiStateTransport } from '../web/lib/ui-state-transport.js';
import { StudioController } from '../web/lib/controller.js';

const snapshot = () => ({
  documentId: 'document-a',
  pdfEditing: {
    loaded: true,
    documentId: 'document-a',
    modelPageId: 'page-a',
    sourceId: 'source-a',
    pageIndex: 0,
    objectRevision: 'source-a:1',
    objectViewGeometryKey: '[1,0,0,1,0,0]',
    objects: [
      {
        id: 'a',
        viewHit: {
          path: Array.from({ length: 2000 }, (_, index) => ({ type: 'line', to: [index, 0] })),
        },
      },
    ],
    objectClips: [{ segments: [], parent: null }],
    selectedObjectIds: [],
    objectSelectionRevision: 1,
    draft: { objectSnap: 'true' },
  },
});

const receiver = () => {
  const packets = [];
  return {
    packets,
    studioSetState(json) {
      packets.push(JSON.parse(json));
    },
  };
};

test('selection-only delivery omits inventory serialization and leaves public snapshots complete', () => {
  const transport = new UiStateTransport(),
    runtime = receiver(),
    state = snapshot();
  let geometrySerializations = 0;
  state.pdfEditing.objects[0].toJSON = function () {
    geometrySerializations++;
    return { id: this.id, viewHit: this.viewHit };
  };
  const first = transport.send(state, runtime);
  assert.equal(first.reference, false);
  assert.equal(geometrySerializations, 1);
  state.pdfEditing.selectedObjectIds = ['a'];
  state.pdfEditing.objectSelectionRevision++;
  const second = transport.send(state, runtime);
  assert.equal(second.reference, true);
  assert.equal(geometrySerializations, 1, 'cached paths must not be traversed by JSON.stringify');
  assert.ok(second.characters < first.characters / 50);
  assert.equal(
    runtime.packets[1].pdfEditing.objectInventoryKey,
    runtime.packets[0].pdfEditing.objectInventoryKey,
  );
  assert.equal(Object.hasOwn(runtime.packets[1].pdfEditing, 'objects'), false);
  assert.equal(Object.hasOwn(runtime.packets[1].pdfEditing, 'objectClips'), false);
  assert.deepEqual(runtime.packets[1].pdfEditing.selectedObjectIds, ['a']);
  assert.equal(state.pdfEditing.objects[0].viewHit.path.length, 2000);
  assert.equal(state.pdfEditing.objectClips.length, 1);
  assert.equal(Object.hasOwn(state.pdfEditing, 'objectInventoryKey'), false);
});

test('document, page, immutable source, object revision and projection transitions resend canonical geometry', () => {
  for (const [field, changed] of [
    ['documentId', 'document-b'],
    ['modelPageId', 'page-b'],
    ['sourceId', 'source-b'],
    ['pageIndex', 1],
    ['objectRevision', 'source-a:2'],
    ['objectViewGeometryKey', '[0,1,-1,0,1,0]'],
  ]) {
    const transport = new UiStateTransport(),
      runtime = receiver(),
      state = snapshot();
    const first = transport.send(state, runtime);
    state.pdfEditing[field] = changed;
    const next = transport.send(state, runtime);
    assert.equal(next.reference, false, field);
    assert.notEqual(next.key, first.key, field);
    assert.ok(Array.isArray(runtime.packets[1].pdfEditing.objects), field);
    assert.equal(transport.send(state, runtime).reference, true);
  }
});

test('replaced arrays, bridge recreation, unloaded state and explicit reset invalidate the delivery base', () => {
  const transport = new UiStateTransport(),
    runtime = receiver(),
    state = snapshot();
  transport.send(state, runtime);
  state.pdfEditing.objects = [...state.pdfEditing.objects];
  assert.equal(transport.send(state, runtime).reference, false);
  state.pdfEditing.objectClips = [...state.pdfEditing.objectClips];
  assert.equal(transport.send(state, runtime).reference, false);
  const replacement = receiver();
  assert.equal(transport.send(state, replacement).reference, false);
  replacement.studioSetState = (json) => replacement.packets.push(JSON.parse(json));
  assert.equal(transport.send(state, replacement).reference, false);
  transport.send(
    { ...state, pdfEditing: { loaded: false, objects: [], objectClips: [] } },
    replacement,
  );
  assert.equal(transport.accepted, null);
  assert.equal(transport.send(state, replacement).reference, false);
  transport.reset();
  assert.equal(transport.send(state, replacement).reference, false);
});

test('failed full delivery is never acknowledged and a missing native reference repairs itself once', () => {
  const transport = new UiStateTransport(),
    state = snapshot(),
    runtime = receiver();
  const deliver = runtime.studioSetState;
  let reject = true;
  runtime.studioSetState = function (json) {
    if (reject) throw new Error('View unavailable');
    deliver.call(this, json);
  };
  assert.throws(() => transport.send(state, runtime), /View unavailable/);
  assert.equal(transport.accepted, null);
  reject = false;
  assert.equal(transport.send(state, runtime).reference, false);
  let attempts = 0;
  const recreatedRuntime = receiver();
  recreatedRuntime.studioSetState = function (json) {
    attempts++;
    const value = JSON.parse(json);
    if (!Object.hasOwn(value.pdfEditing, 'objects')) throw new Error('Unknown inventory reference');
    this.packets.push(value);
  };
  transport.send(state, recreatedRuntime);
  const repaired = transport.send(state, recreatedRuntime);
  assert.equal(attempts, 3);
  assert.equal(repaired.reference, false);
  assert.equal(recreatedRuntime.packets.length, 2);
  assert.deepEqual(recreatedRuntime.packets[1], recreatedRuntime.packets[0]);
});

test('controller publication remains coalesced and uses references without changing snapshot introspection', async () => {
  const runtime = receiver(),
    state = snapshot();
  const controller = Object.assign(Object.create(StudioController.prototype), {
    runtime,
    readyState: true,
    publishPending: false,
    snapshot() {
      return state;
    },
  });
  controller.publish();
  controller.publish();
  await Promise.resolve();
  assert.equal(runtime.packets.length, 1);
  state.pdfEditing.selectedObjectIds = ['a'];
  controller.publish();
  await Promise.resolve();
  assert.equal(runtime.packets.length, 2);
  assert.equal(Object.hasOwn(runtime.packets[1].pdfEditing, 'objects'), false);
  assert.equal(controller.snapshot().pdfEditing.objects[0].id, 'a');
  assert.equal(controller.publishPending, false);
});
