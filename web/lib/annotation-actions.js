import { clamp, pipelinePlan } from './model.js';
import {
  ANNOTATION_KINDS,
  createAnnotation,
  updateAnnotation,
  duplicateAnnotation,
  deleteAnnotation,
  addReply,
  updateReply,
  deleteReply,
  setAnnotationResolved,
  moveAnnotation,
  resizeAnnotation,
} from './annotations.js';

export function annotationTool(studio, tool) {
  studio.annotationStyles ||= new Map();
  const fields = ['annotationColor', 'annotationOpacity', 'annotationWidth', 'annotationFill'];
  if (ANNOTATION_KINDS.includes(studio.tool))
    studio.annotationStyles.set(
      studio.tool,
      Object.fromEntries(fields.map((key) => [key, studio[key]])),
    );
  if (ANNOTATION_KINDS.includes(tool) && tool !== studio.tool) {
    const style = studio.annotationStyles.get(tool) || {
      annotationColor: tool === 'highlight' || tool === 'note' ? '#ffd43b' : '#1a1a1a',
      annotationOpacity: tool === 'highlight' ? 0.32 : 1,
      annotationWidth: 2,
      annotationFill: 'none',
    };
    Object.assign(studio, style);
  }
  studio.selectedAnnotationId = null;
}

export function annotationDefaults(studio, key, value) {
  const fields = {
    text: ['annotationText', () => String(value ?? '').slice(0, 100000)],
    contents: ['annotationContents', () => String(value ?? '').slice(0, 100000)],
    author: ['annotationAuthor', () => String(value ?? '').slice(0, 1000)],
    stamp: ['annotationStamp', () => String(value ?? '').slice(0, 1000)],
    size: ['annotationSize', () => clamp(value, 6, 96)],
    width: ['annotationWidth', () => clamp(value, 0.5, 12)],
    opacity: ['annotationOpacity', () => clamp(value, 0.05, 1)],
    color: ['annotationColor', () => (/^#[\da-f]{6}$/i.test(value) ? value : undefined)],
    fill: [
      'annotationFill',
      () =>
        value == null || value === 'none' || value === ''
          ? 'none'
          : /^#[\da-f]{6}$/i.test(value)
            ? value
            : undefined,
    ],
  };
  if (!fields[key]) return;
  const [field, read] = fields[key],
    next = read();
  if (next !== undefined && studio[field] !== next) {
    studio[field] = next;
    studio.publish();
  }
}

export function dispatchAnnotation(studio, command) {
  const { type, id } = command;
  if (type === 'annotation-paste') {
    if (!studio.page || !studio.annotationClipboard || studio.compare) return;
    const copied = moveAnnotation(duplicateAnnotation(studio.annotationClipboard), 0.02, 0.02);
    const pageId = studio.page.id;
    studio.change('Paste annotation', (doc) =>
      doc.pages.find((p) => p.id === pageId).annotations.push(copied),
    );
    studio.selectedAnnotationId = copied.id;
    studio.tool = 'select';
    studio.publish();
    return;
  }
  if (type === 'annotate') {
    if (!studio.page || studio.compare || !ANNOTATION_KINDS.includes(command.kind)) return;
    const annotation = createAnnotation(command.kind, {
      ...(command.point ? { point: command.point } : {}),
      ...(command.points ? { points: command.points } : {}),
      ...(command.quads ? { quads: command.quads } : {}),
      color: studio.annotationColor,
      opacity: studio.annotationOpacity ?? (command.kind === 'highlight' ? 0.32 : 1),
      width: (studio.annotationWidth ?? 2) / 595,
      size: (studio.annotationSize ?? 16) / 595,
      ...(studio.annotationFill && studio.annotationFill !== 'none'
        ? { fill: studio.annotationFill }
        : {}),
      author: studio.annotationAuthor || 'You',
      contents: studio.annotationContents || '',
      ...(['text', 'text-box', 'callout', 'stamp'].includes(command.kind)
        ? {
            text:
              command.kind === 'stamp'
                ? studio.annotationStamp || 'APPROVED'
                : studio.annotationText || '',
          }
        : {}),
    });
    const pageId = studio.page.id;
    studio.change('Add annotation', (doc) =>
      doc.pages.find((p) => p.id === pageId).annotations.push(annotation),
    );
    studio.selectedAnnotationId = annotation.id;
    studio.publish();
    return;
  }
  if (type === 'annotation-select' && !id) {
    studio.selectedAnnotationId = null;
    studio.publish();
    return;
  }
  const page = studio.document.pages.find((p) => p.annotations.some((a) => a.id === id));
  if (!page) return;
  const annotation = page.annotations.find((a) => a.id === id);
  if (type === 'annotation-select') {
    studio.selectedId = page.id;
    studio.selection = new Set([page.id]);
    studio.selectedAnnotationId = id;
    studio.tool = 'select';
    studio.draftCrop = null;
    studio.compare = false;
    studio.interactionEpoch++;
    studio.lastEdit = null;
    studio.publish();
    studio.scheduleRender();
    return;
  }
  let updated, label;
  switch (type) {
    case 'annotation-copy':
    case 'annotation-cut': {
      if (type === 'annotation-cut' && annotation.locked)
        throw new Error('Unlock the annotation before cutting it.');
      studio.annotationClipboard = structuredClone(annotation);
      if (type === 'annotation-cut')
        studio.change('Cut annotation', (doc) => {
          const target = doc.pages.find((p) => p.id === page.id);
          target.annotations = deleteAnnotation(target.annotations, id);
        });
      studio.status =
        type === 'annotation-copy' ? 'Annotation copied within Pdf Studio' : 'Annotation cut';
      studio.publish();
      return;
    }
    case 'annotation-layer': {
      if (annotation.locked) throw new Error('Unlock the annotation before arranging it.');
      if (!['front', 'back', 'forward', 'backward'].includes(command.direction))
        throw new Error('Invalid annotation arrangement.');
      studio.change('Arrange annotation', (doc) => {
        const items = doc.pages.find((p) => p.id === page.id).annotations;
        const from = items.findIndex((a) => a.id === id);
        const to =
          command.direction === 'front'
            ? items.length - 1
            : command.direction === 'back'
              ? 0
              : Math.max(
                  0,
                  Math.min(items.length - 1, from + (command.direction === 'forward' ? 1 : -1)),
                );
        if (from !== to) items.splice(to, 0, items.splice(from, 1)[0]);
      });
      return;
    }
    case 'annotation-update': {
      const patch = { ...command.patch };
      if (patch.fill === 'none') patch.fill = null;
      updated = updateAnnotation(annotation, patch);
      label = 'Edit annotation';
      break;
    }
    case 'annotation-move':
      updated = moveAnnotation(
        annotation,
        Number(command.delta?.[0] ?? command.dx),
        Number(command.delta?.[1] ?? command.dy),
      );
      label = 'Move annotation';
      break;
    case 'annotation-resize': {
      const [width, height] = pipelinePlan(page, page.width, page.height).logicalSize;
      updated = resizeAnnotation(annotation, command.bounds, { width, height });
      label = 'Resize annotation';
      break;
    }
    case 'annotation-delete':
      studio.change('Delete annotation', (doc) => {
        const target = doc.pages.find((p) => p.id === page.id);
        target.annotations = deleteAnnotation(target.annotations, id);
      });
      return;
    case 'annotation-duplicate': {
      const copy = moveAnnotation(duplicateAnnotation(annotation), 0.02, 0.02);
      studio.change('Duplicate annotation', (doc) =>
        doc.pages.find((p) => p.id === page.id).annotations.push(copy),
      );
      studio.selectedAnnotationId = copy.id;
      studio.publish();
      return;
    }
    case 'annotation-reply':
      updated = addReply(annotation, String(command.contents || ''), {
        author: command.author || studio.annotationAuthor || 'You',
        ...(command.inReplyTo ? { inReplyTo: command.inReplyTo } : {}),
      });
      label = 'Reply to comment';
      break;
    case 'annotation-reply-delete':
      updated = deleteReply(annotation, command.replyId);
      label = 'Delete comment reply';
      break;
    case 'annotation-reply-update':
      updated = updateReply(annotation, command.replyId, command.patch, {
        ...(command.expected !== undefined ? { expected: command.expected } : {}),
      });
      label = 'Edit comment reply';
      break;
    case 'annotation-resolve':
      updated = setAnnotationResolved(annotation, command.value);
      label = command.value ? 'Resolve comment' : 'Reopen comment';
      break;
    default:
      throw new Error('Unsupported annotation action.');
  }
  if (updated === annotation) return;
  const replyEdit = type === 'annotation-reply-update';
  if (replyEdit) {
    const scope = JSON.stringify([studio.document.id, page.id, id, command.replyId]);
    // A continuous editor may opt into 700 ms history coalescing, but edits to
    // different replies must never collapse into the same undo entry. Native
    // inline Save sends one complete patch and keeps its own atomic undo step.
    if (command.coalesce !== true || studio.replyEditContext !== scope) studio.lastEdit = null;
    studio.replyEditContext = scope;
  } else studio.replyEditContext = null;
  studio.change(
    label,
    (doc) => {
      const target = doc.pages.find((p) => p.id === page.id);
      target.annotations[target.annotations.findIndex((a) => a.id === id)] = updated;
    },
    {
      coalesce: type === 'annotation-update' || (replyEdit && command.coalesce === true),
      ...(replyEdit ? { render: false } : {}),
    },
  );
}
