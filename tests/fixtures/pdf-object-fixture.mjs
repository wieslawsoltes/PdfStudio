import { readFile } from 'node:fs/promises';
import { createCanvas } from '@napi-rs/canvas';
import fontkit from '@pdf-lib/fontkit';
import { PDFDocument, PDFName, PDFNumber, PDFString, StandardFonts, rgb } from 'pdf-lib';

/** Authored content, shared resources, clipping, and page geometry for independent rendering. */
export async function pdfObjectFixture() {
  const pdf = await PDFDocument.create();
  pdf.registerFontkit(fontkit);
  const fontBytes = new Uint8Array(
    await readFile(
      new URL('../../crates/pdf-studio-document/assets/DejaVuSans.ttf', import.meta.url),
    ),
  );
  const standard = await pdf.embedFont(StandardFonts.Helvetica);
  const embedded = await pdf.embedFont(fontBytes, { subset: true });
  const imageCanvas = createCanvas(16, 12);
  const ctx = imageCanvas.getContext('2d');
  for (const [x, y, color] of [
    [0, 0, '#ec4848'],
    [8, 0, '#2b65df'],
    [0, 6, '#e1bc28'],
    [8, 6, '#4baf62'],
  ]) {
    ctx.fillStyle = color;
    ctx.fillRect(x, y, 8, 6);
  }
  const image = await pdf.embedPng(imageCanvas.toBuffer('image/png'));
  const first = pdf.addPage([600, 800]);
  first.drawText('Editable paragraph', { x: 60, y: 730, size: 20, font: standard });
  first.drawText('Embedded Zażółć gęślą', { x: 60, y: 690, size: 16, font: embedded });
  first.drawImage(image, { x: 60, y: 500, width: 120, height: 90 });
  first.drawImage(image, { x: 260, y: 500, width: 120, height: 90 });
  first.drawRectangle({
    x: 60,
    y: 350,
    width: 120,
    height: 80,
    color: rgb(0.12, 0.45, 0.78),
    borderColor: rgb(0.05, 0.18, 0.28),
    borderWidth: 2,
  });

  const inner = pdf.context.register(
    pdf.context.flateStream('q 0.5 0.2 0.7 rg 0 0 40 40 re f Q\n', {
      Type: 'XObject',
      Subtype: 'Form',
      BBox: [0, 0, 40, 40],
      Resources: {},
    }),
  );
  const outer = pdf.context.register(
    pdf.context.flateStream(
      'q 0.93 0.95 0.98 rg 0 0 100 100 re f Q\nq 1.5 0 0 1.5 20 20 cm /Inner Do Q\n',
      {
        Type: 'XObject',
        Subtype: 'Form',
        BBox: [0, 0, 100, 100],
        Resources: { XObject: { Inner: inner } },
      },
    ),
  );
  const formName = first.node.newXObject('SharedForm', outer).toString();
  first.node.addContentStream(
    pdf.context.register(
      pdf.context.flateStream(
        `q 1 0 0 1 390 350 cm ${formName} Do Q\nq 1 0 0 1 390 220 cm ${formName} Do Q\n` +
          'q 60 220 120 80 re W n 0.87 0.24 0.18 rg 40 200 160 120 re f Q\n' +
          'q 0.2 0.65 0.4 rg 260 350 m 280 450 340 450 360 350 c h f Q\n',
      ),
    ),
  );

  const second = pdf.addPage([600, 800]);
  second.setMediaBox(-50, -30, 600, 800);
  second.setCropBox(-25, -10, 550, 750);
  second.node.set(PDFName.of('Rotate'), PDFNumber.of(90));
  second.node.set(PDFName.of('UserUnit'), PDFNumber.of(1.25));
  second.drawText('Rotated source page', { x: 60, y: 650, size: 18, font: standard });
  second.drawImage(image, { x: 80, y: 80, width: 160, height: 120 });
  second.drawRectangle({ x: 100, y: 350, width: 140, height: 90, color: rgb(0.18, 0.55, 0.32) });
  pdf.catalog.set(
    PDFName.of('PdfStudioObjectFixture'),
    PDFString.of('preserve unknown catalog data'),
  );
  await pdf.attach(
    new TextEncoder().encode('Preserve this attachment during content editing.'),
    'objects-evidence.txt',
  );
  pdf.setTitle('PDF object editing fixture');
  return {
    bytes: new Uint8Array(await pdf.save()),
    fontBytes,
    imageBounds: [
      [60, 500, 180, 590],
      [260, 500, 380, 590],
    ],
    text: 'Editable paragraph',
    embeddedText: 'Embedded Zażółć gęślą',
  };
}

export function replacementImageFixture() {
  const canvas = createCanvas(16, 12);
  const ctx = canvas.getContext('2d');
  ctx.fillStyle = 'rgba(20, 170, 210, 0.5)';
  ctx.fillRect(0, 0, 16, 12);
  ctx.fillStyle = '#7020c0';
  ctx.fillRect(6, 0, 4, 12);
  return {
    width: 16,
    height: 12,
    rgba: new Uint8Array(ctx.getImageData(0, 0, 16, 12).data),
    png: new Uint8Array(canvas.toBuffer('image/png')),
  };
}
