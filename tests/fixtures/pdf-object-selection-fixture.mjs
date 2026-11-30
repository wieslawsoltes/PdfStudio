import { PDFDocument, PDFName, PDFNumber, StandardFonts } from 'pdf-lib';

/** Disjoint authored regions deliberately distinguish painted geometry from AABBs. */
export async function objectSelectionFixture({ denseCount = 8192 } = {}) {
  const pdf = await PDFDocument.create();
  const page = pdf.addPage([600, 800]);
  const font = await pdf.embedFont(StandardFonts.Helvetica);
  const fontName = page.node.newFontDictionary('SelectionFont', font.ref).toString();
  const image = pdf.context.register(
    pdf.context.stream(new Uint8Array([30, 180, 90]), {
      Type: 'XObject',
      Subtype: 'Image',
      Width: 1,
      Height: 1,
      ColorSpace: 'DeviceRGB',
      BitsPerComponent: 8,
    }),
  );
  const imageName = page.node.newXObject('SkewImage', image).toString();
  const transparent = pdf.context.register(pdf.context.obj({ Type: 'ExtGState', ca: 0, CA: 0 }));
  const alphaName = page.node.newExtGState('Invisible', transparent).toString();
  const inner = pdf.context.register(
    pdf.context.flateStream('0.4 0.1 0.8 rg 0 0 30 30 re f', {
      Type: 'XObject',
      Subtype: 'Form',
      BBox: [0, 0, 30, 30],
      Resources: {},
    }),
  );
  const group = pdf.context.register(
    pdf.context.flateStream(
      [
        '0.95 0.5 0.1 rg 10 10 30 40 re f',
        'q 1 0 0 1 70 70 cm /Inner Do Q',
        // This child survives clip-AABB rejection but lies wholly in the
        // even-odd hole. It must not block containment of the painted group.
        'q 0 0 120 120 re 45 45 20 20 re W* n 0 g 50 50 10 10 re f Q',
      ].join('\n'),
      {
        Type: 'XObject',
        Subtype: 'Form',
        BBox: [0, 0, 120, 120],
        Resources: { XObject: { Inner: inner } },
      },
    ),
  );
  const groupName = page.node.newXObject('SparseGroup', group).toString();
  const content = [
    // Even-odd ring above a background: the hole must pass through.
    '0.88 0.92 0.97 rg 40 600 160 160 re f',
    '0.1 0.4 0.75 rg 60 620 120 120 re 90 650 60 60 re f*',
    // A diagonal stroke and a dash gap; neither paints the rest of its AABB.
    'q 0.7 0.1 0.2 RG 6 w 250 620 m 390 740 l S Q',
    'q 0.1 0.6 0.4 RG 4 w [20 20] 0 d 240 600 m 400 600 l S Q',
    // Sheared image: the empty corners of its AABB belong to the background.
    '0.92 0.94 0.96 rg 420 615 145 145 re f',
    `q 100 35 25 90 430 625 cm ${imageName} Do Q`,
    // A genuine clipping hole, distinct from an object's own fill rule.
    '0.85 0.89 0.94 rg 40 410 160 160 re f',
    'q 60 430 120 120 re 90 460 60 60 re W* n 0.95 0.4 0.08 rg 30 400 180 180 re f Q',
    // Closed stroke has a selectable border, but an empty interior.
    'q 0.2 0.35 0.7 RG 4 w 240 430 140 120 re S Q',
    // Text lies above a filled background; spaces are not glyph hit targets.
    '0.93 0.94 0.96 rg 410 470 160 60 re f',
    `BT ${fontName} 18 Tf 0 g 1 0 0 1 425 492 Tm (A    B) Tj ET`,
    // Three overlapping, independent paints for deterministic cycling.
    '0.6 0.65 0.7 rg 40 220 110 120 re f',
    '0.85 0.2 0.25 rg 60 240 110 120 re f',
    '0.1 0.4 0.8 rg 80 260 110 120 re f',
    // Sparse nested group: its unpainted BBox is not a target.
    `q 1 0 0 1 270 220 cm ${groupName} Do Q`,
    // Zero alpha is inspector-editable, but cannot steal native hits.
    '0.2 0.65 0.4 rg 440 220 120 140 re f',
    `q ${alphaName} gs 1 0 0 rg 440 220 120 140 re f Q`,
    // Isolated marquee and snapping targets.
    '0.2 0.55 0.8 rg 40 60 90 70 re f',
    '0.8 0.35 0.2 rg 170 60 50 70 re f',
  ].join('\n');
  page.node.addContentStream(pdf.context.register(pdf.context.flateStream(content)));
  const dense = pdf.addPage([600, 800]);
  const commands = ['0.13 0.45 0.7 rg'];
  for (let i = 0; i < denseCount; i++) {
    const column = i % 128,
      row = Math.floor(i / 128);
    commands.push(`${20 + column * 4.375} ${30 + row * 11.5} 2.5 5 re f`);
  }
  dense.node.addContentStream(pdf.context.register(pdf.context.flateStream(commands.join('\n'))));
  // Offset CropBox and UserUnit exercise the same projection used by real pages.
  const rotated = pdf.addPage([600, 800]);
  rotated.setMediaBox(-50, -30, 600, 800);
  rotated.setCropBox(-25, -10, 550, 750);
  rotated.node.set(PDFName.of('Rotate'), PDFNumber.of(90));
  rotated.node.set(PDFName.of('UserUnit'), PDFNumber.of(1.25));
  rotated.node.addContentStream(
    pdf.context.register(
      pdf.context.flateStream(
        '0.8 0.88 0.95 rg 40 100 180 180 re f 0.1 0.4 0.75 rg 60 120 140 140 re 100 160 60 60 re f*',
      ),
    ),
  );
  pdf.setTitle('Precision object selection and dense-page fixture');
  return { bytes: new Uint8Array(await pdf.save()), denseCount };
}
