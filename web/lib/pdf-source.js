import { PDFDocument, PDFName, PDFDict } from 'pdf-lib';
import fontkit from '@pdf-lib/fontkit';

/** Use the visible page bounds, including nonzero MediaBox/CropBox origins. */
export function visibleBox(page) {
  const media = page.getMediaBox(),
    crop = page.getCropBox();
  const left = Math.max(media.x, crop.x),
    bottom = Math.max(media.y, crop.y),
    right = Math.min(media.x + media.width, crop.x + crop.width),
    top = Math.min(media.y + media.height, crop.y + crop.height);
  if (![left, bottom, right, top].every(Number.isFinite) || right <= left || top <= bottom)
    throw new Error('The PDF page has invalid visible bounds.');
  return { left, bottom, right, top };
}

/** Flatten form widget appearances on an in-memory copy before embedding pages. */
export async function loadVectorSource(blob, fontBytes) {
  const document = await PDFDocument.load(await blob.arrayBuffer());
  const form = document.getForm();
  if (form.hasXFA()) return { document, reason: 'XFA forms require a rendered appearance' };
  const fields = form.getFields();
  if (fields.length) {
    if (form.acroForm.dict.get(PDFName.of('NeedAppearances'))?.asBoolean?.())
      for (const field of fields) form.markFieldAsDirty(field.ref);
    if (fields.some((field) => field.needsAppearancesUpdate())) {
      document.registerFontkit(fontkit);
      const font = await document.embedFont(fontBytes, { subset: true });
      form.updateFieldAppearances(font);
    }
    form.flatten({ updateFieldAppearances: false });
    // Newly embedded fonts are lazy in pdf-lib. Materialize them before the
    // target document copies the flattened appearance's resource dictionary.
    await document.flush();
    // pdf-lib can leave references to deleted widgets in Annots after flatten.
    // Remove only dangling references; live unsupported widgets fall back below.
    for (const page of document.getPages()) {
      const annotations = page.node.Annots();
      if (!annotations) continue;
      for (let i = annotations.size() - 1; i >= 0; i--)
        if (!document.context.lookup(annotations.get(i))) annotations.remove(i);
    }
  }
  return { document, reason: null };
}

/** Link actions are preserved separately; other annotations need PDF.js flattening. */
export function pageNeedsRaster(page) {
  const annotations = page.node.Annots();
  if (!annotations) return false;
  for (let i = 0; i < annotations.size(); i++) {
    const annotation = page.doc.context.lookup(annotations.get(i));
    if (!(annotation instanceof PDFDict)) return true;
    if (annotation.get(PDFName.of('Subtype'))?.toString() !== '/Link') return true;
  }
  return false;
}

export function nativePageSize(page) {
  const box = visibleBox(page),
    rotation = ((page.getRotation().angle % 360) + 360) % 360;
  const unit = page.node.get(PDFName.of('UserUnit'))?.asNumber?.() || 1;
  if (![0, 90, 180, 270].includes(rotation) || !Number.isFinite(unit) || unit <= 0)
    throw new Error('Unsupported PDF page transform.');
  const width = (box.right - box.left) * unit,
    height = (box.top - box.bottom) * unit;
  return rotation % 180 ? [height, width] : [width, height];
}

/** Map a native PDF point through clipping and total clockwise page rotation. */
export function transformedPoint(point, box, rotation, g) {
  const u = (point[0] - box.left) / (box.right - box.left),
    v = (point[1] - box.bottom) / (box.top - box.bottom);
  const [x, y] =
    rotation === 90
      ? [v, 1 - u]
      : rotation === 180
        ? [1 - u, 1 - v]
        : rotation === 270
          ? [1 - v, u]
          : [u, v];
  return [g.left + x * g.width, g.bottom + y * g.height];
}

/** Preserve URI hyperlinks without copying unrelated source page dictionaries. */
export function copyUriLinks(source, target, box, rotation, g) {
  const annotations = source.node.Annots();
  if (!annotations) return;
  const copied = [];
  for (let i = 0; i < annotations.size(); i++) {
    const annotation = source.doc.context.lookup(annotations.get(i));
    if (!(annotation instanceof PDFDict)) continue;
    const action = annotation.lookupMaybe(PDFName.of('A'), PDFDict);
    if (
      annotation.get(PDFName.of('Subtype'))?.toString() !== '/Link' ||
      action?.get(PDFName.of('S'))?.toString() !== '/URI'
    )
      continue;
    const uri = action.get(PDFName.of('URI'));
    const rectangle = annotation.get(PDFName.of('Rect'))?.asArray?.();
    if (!uri?.decodeText || rectangle?.length !== 4) continue;
    const values = rectangle.map((v) => v.asNumber?.());
    if (values.some((v) => !Number.isFinite(v))) continue;
    const left = Math.max(Math.min(values[0], values[2]), box.left),
      bottom = Math.max(Math.min(values[1], values[3]), box.bottom),
      right = Math.min(Math.max(values[0], values[2]), box.right),
      top = Math.min(Math.max(values[1], values[3]), box.top);
    if (right <= left || top <= bottom) continue;
    const p1 = transformedPoint([left, bottom], box, rotation, g);
    const p2 = transformedPoint([right, top], box, rotation, g);
    const rect = [
      Math.min(p1[0], p2[0]),
      Math.min(p1[1], p2[1]),
      Math.max(p1[0], p2[0]),
      Math.max(p1[1], p2[1]),
    ];
    if (rect[2] <= rect[0] || rect[3] <= rect[1]) continue;
    copied.push(
      target.doc.context.register(
        target.doc.context.obj({
          Type: 'Annot',
          Subtype: 'Link',
          Rect: rect,
          Border: [0, 0, 0],
          A: { Type: 'Action', S: 'URI', URI: uri.clone() },
        }),
      ),
    );
  }
  if (copied.length) target.node.set(PDFName.of('Annots'), target.doc.context.obj(copied));
}
