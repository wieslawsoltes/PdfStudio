/**
 * The native view retains one immutable object inventory. Selection, drafts,
 * progress and other small state changes refer to that inventory instead of
 * serializing every path and glyph again. Public controller snapshots remain
 * complete; this protocol is private to the synchronous native state bridge.
 */
export class UiStateTransport {
  constructor() {
    this.accepted = null;
    this.generation = 0;
    this.lastDelivery = null;
  }

  reset() {
    this.accepted = null;
  }

  inventory(snapshot, runtime) {
    const editing = snapshot.pdfEditing;
    if (
      !editing?.loaded ||
      !editing.objectRevision ||
      !Array.isArray(editing.objects) ||
      !Array.isArray(editing.objectClips)
    )
      return null;
    return {
      binding: JSON.stringify([
        editing.documentId,
        editing.modelPageId,
        editing.sourceId,
        editing.pageIndex,
        editing.objectRevision,
        editing.objectViewGeometryKey,
      ]),
      objects: editing.objects,
      clips: editing.objectClips,
      runtime,
      bridge: runtime.studioSetState,
    };
  }

  send(snapshot, runtime) {
    const inventory = this.inventory(snapshot, runtime);
    const previous = this.accepted;
    const reusable =
      !!inventory &&
      !!previous &&
      inventory.binding === previous.binding &&
      inventory.objects === previous.objects &&
      inventory.clips === previous.clips &&
      inventory.runtime === previous.runtime &&
      inventory.bridge === previous.bridge;
    const key = reusable
      ? previous.key
      : inventory
        ? `${++this.generation}:${inventory.binding}`
        : null;
    const serialize = (reference) => {
      if (!inventory) return JSON.stringify(snapshot);
      const editing = { ...snapshot.pdfEditing, objectInventoryKey: key };
      if (reference) {
        delete editing.objects;
        delete editing.objectClips;
      }
      return JSON.stringify({ ...snapshot, pdfEditing: editing });
    };
    let reference = reusable;
    let payload = serialize(reference);
    try {
      runtime.studioSetState(payload);
    } catch (error) {
      this.reset();
      // The native runtime can be recreated independently of the host. A
      // missing reference is repaired once with a complete, identical state.
      if (!reference) throw error;
      reference = false;
      payload = serialize(false);
      runtime.studioSetState(payload);
    }
    // Failed deliveries never become the base for a subsequent reference.
    this.accepted = inventory ? { ...inventory, key } : null;
    this.lastDelivery = { reference, characters: payload.length, key };
    return this.lastDelivery;
  }
}
