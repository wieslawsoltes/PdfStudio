import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createCanvas, ImageData } from '@napi-rs/canvas';
import { imageDataCanvas, pixelBytes, thumbnail } from '../web/lib/images.js';
import { StudioController } from '../web/lib/controller.js';

Object.assign(globalThis, {
  ImageData,
  document: { createElement: () => createCanvas(1, 1) },
});

test('pixel handoff views the exact byte slice without copying or detaching its buffer', () => {
  const source = new Uint8ClampedArray([
    91, 92, 93, 94, 1, 2, 3, 255, 5, 6, 7, 255, 95, 96, 97, 98,
  ]);
  const pixels = source.subarray(4, 12);
  const bytes = pixelBytes(pixels);
  assert(bytes instanceof Uint8Array);
  assert.equal(bytes.buffer, source.buffer);
  assert.equal(bytes.byteOffset, pixels.byteOffset);
  assert.equal(bytes.byteLength, 8);
  assert.deepEqual([...bytes], [1, 2, 3, 255, 5, 6, 7, 255]);
  bytes[0] = 42;
  assert.equal(source[4], 42);
  assert.equal(source.byteLength, 16);

  let delivered;
  StudioController.prototype.setPreview.call(
    {
      runtime: {
        studioSetPreview: (...args) => {
          delivered = args;
        },
      },
    },
    { width: 2, height: 1, pixels },
  );
  assert.equal(delivered[0].buffer, source.buffer);
  assert.equal(delivered[0].byteOffset, 4);
  assert.equal(delivered[0].byteLength, 8);
  assert.deepEqual(delivered.slice(1), [2, 1]);
  assert.equal(pixelBytes(bytes), bytes, 'An existing Uint8Array needs no replacement view');
});

test('canvas conversion respects offset RGBA views and leaves source pixels intact', () => {
  const source = new Uint8ClampedArray([9, 9, 9, 9, 255, 0, 0, 255, 0, 255, 0, 255, 8, 8, 8, 8]);
  const before = source.slice();
  const canvas = imageDataCanvas({ width: 2, height: 1, pixels: source.subarray(4, 12) });
  assert.deepEqual(
    [...canvas.getContext('2d').getImageData(0, 0, 2, 1).data],
    [255, 0, 0, 255, 0, 255, 0, 255],
  );
  assert.deepEqual(source, before);
});

test('thumbnails fit both axes for ordinary, extremely tall and extremely wide pages', () => {
  for (const [width, height, expectedWidth, expectedHeight] of [
    [2, 3, 130, 195],
    [3, 2, 130, 87],
    [1, 8192, 1, 195],
    [8192, 1, 130, 1],
    [1, 1, 130, 130],
  ]) {
    const image = { width, height, pixels: new Uint8ClampedArray(width * height * 4).fill(255) };
    const output = thumbnail(image);
    assert.deepEqual([output.width, output.height], [expectedWidth, expectedHeight]);
    assert(output.width >= 1 && output.width <= 130);
    assert(output.height >= 1 && output.height <= 195);
    assert.equal(output.pixels.byteLength, output.width * output.height * 4);
    const centre =
      (Math.floor(output.height / 2) * output.width + Math.floor(output.width / 2)) * 4;
    assert.deepEqual([...output.pixels.subarray(centre, centre + 4)], [255, 255, 255, 255]);
    assert.equal(image.pixels.byteLength, width * height * 4);
  }
});

test('thumbnail sizing honors a custom bound and rejects invalid allocation sizes', () => {
  const image = { width: 2, height: 3, pixels: new Uint8ClampedArray(24).fill(255) };
  const custom = thumbnail(image, 80);
  assert.deepEqual([custom.width, custom.height], [80, 120]);
  const minimum = thumbnail(image, 0.1);
  assert.deepEqual([minimum.width, minimum.height], [1, 1]);
  for (const width of [0, -1, NaN, Infinity])
    assert.throws(() => thumbnail(image, width), /Invalid thumbnail size/);
});
