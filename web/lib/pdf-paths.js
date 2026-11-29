import { point } from './pdf-objects-geometry.js';

const PAINTS = new Set(['stroke', 'fill', 'fill_even_odd', 'fill_stroke', 'fill_stroke_even_odd']);
const MAX_SEGMENTS = 20000;
const coordinate = (value) => {
  if (
    !Array.isArray(value) ||
    value.length !== 2 ||
    !value.every((number) => Number.isFinite(number) && Math.abs(number) <= 1e9)
  )
    throw new Error('A path point must contain two finite, bounded coordinates.');
  return [...value];
};
const lerp = (a, b, t) => a.map((v, i) => v + (b[i] - v) * t);

/** Editable paths retain their PDF paint operator and explicit subpath boundaries. */
export function validatePath(path) {
  if (
    !path ||
    !PAINTS.has(path.paint) ||
    !Array.isArray(path.segments) ||
    !path.segments.length ||
    path.segments.length > MAX_SEGMENTS
  )
    throw new Error('The PDF path has an invalid paint operator or segment count.');
  let started = false,
    draws = 0;
  const segments = path.segments.map((segment) => {
    if (!segment || !['move', 'line', 'cubic', 'close'].includes(segment.type))
      throw new Error('The PDF path contains an unsupported segment.');
    if (segment.type === 'move') started = true;
    else if (!started) throw new Error('A PDF subpath must start with a move.');
    if (segment.type === 'close') return { type: 'close' };
    const result = { type: segment.type, to: coordinate(segment.to) };
    if (segment.type !== 'move') draws++;
    if (segment.type === 'cubic') {
      result.control1 = coordinate(segment.control1);
      result.control2 = coordinate(segment.control2);
    }
    return result;
  });
  if (!draws) throw new Error('A path must retain at least one drawable segment.');
  return { paint: path.paint, segments };
}

export function transformPath(path, matrix) {
  const result = validatePath(path);
  for (const segment of result.segments)
    for (const key of ['to', 'control1', 'control2'])
      if (segment[key]) segment[key] = point(matrix, segment[key]);
  return result;
}

function segmentAt(path, index) {
  if (!Number.isInteger(index) || index < 0 || index >= path.segments.length)
    throw new Error('The selected path node no longer exists.');
  return path.segments[index];
}

export function pathPoint(path, index, handle = 'anchor') {
  const segment = segmentAt(path, index);
  const key = handle === 'anchor' ? 'to' : handle;
  if (!['to', 'control1', 'control2'].includes(key) || !segment[key])
    throw new Error('The selected path handle no longer exists.');
  return coordinate(segment[key]);
}

function startAt(path, index) {
  let current, start;
  for (let i = 0; i < index; i++) {
    const segment = path.segments[i];
    if (segment.type === 'move') current = start = segment.to;
    else if (segment.type === 'close') current = start;
    else current = segment.to;
  }
  if (!current) throw new Error('This segment has no preceding path anchor.');
  return current;
}

/** Moving an anchor carries its adjacent Bézier controls without changing their offsets. */
export function movePathNode(path, index, handle, value, { keepTangent = false } = {}) {
  const result = validatePath(path),
    segment = segmentAt(result, index);
  const before = pathPoint(result, index, handle),
    next = coordinate(value);
  const key = handle === 'anchor' ? 'to' : handle;
  segment[key] = next;
  if (handle === 'anchor') {
    const delta = next.map((v, i) => v - before[i]);
    if (segment.type === 'cubic') segment.control2 = segment.control2.map((v, i) => v + delta[i]);
    const following = result.segments[index + 1];
    if (following?.type === 'cubic')
      following.control1 = following.control1.map((v, i) => v + delta[i]);
  } else if (keepTangent) {
    const anchor = handle === 'control1' ? startAt(result, index) : segment.to;
    const opposite =
      handle === 'control1' ? result.segments[index - 1] : result.segments[index + 1];
    const oppositeKey = handle === 'control1' ? 'control2' : 'control1';
    if (opposite?.type === 'cubic') {
      const old = opposite[oppositeKey],
        length = Math.hypot(old[0] - anchor[0], old[1] - anchor[1]);
      const direction = next.map((v, i) => v - anchor[i]),
        magnitude = Math.hypot(...direction);
      if (magnitude > 1e-12)
        opposite[oppositeKey] = anchor.map((v, i) => v - (direction[i] * length) / magnitude);
    }
  }
  return result;
}

/** Exact de Casteljau subdivision preserves the original curve when inserting a node. */
export function insertPathNode(path, index, t = 0.5) {
  const result = validatePath(path);
  let segment = segmentAt(result, index);
  if (!(Number.isFinite(t) && t > 0 && t < 1))
    throw new Error('A new node must lie inside the selected segment.');
  if (result.segments.length >= MAX_SEGMENTS) throw new Error('The path has too many nodes.');
  if (segment.type === 'move') {
    index++;
    segment = segmentAt(result, index);
    if (segment.type === 'move') throw new Error('Choose a drawable segment to split.');
  }
  const start = startAt(result, index);
  if (segment.type === 'cubic') {
    const a = lerp(start, segment.control1, t),
      b = lerp(segment.control1, segment.control2, t);
    const c = lerp(segment.control2, segment.to, t),
      d = lerp(a, b, t),
      e = lerp(b, c, t);
    const middle = lerp(d, e, t);
    result.segments.splice(
      index,
      1,
      { type: 'cubic', control1: a, control2: d, to: middle },
      { type: 'cubic', control1: e, control2: c, to: segment.to },
    );
  } else if (segment.type === 'line') {
    result.segments.splice(index, 0, { type: 'line', to: lerp(start, segment.to, t) });
  } else if (segment.type === 'close') {
    let first = index - 1;
    while (first >= 0 && result.segments[first].type !== 'move') first--;
    if (first < 0) throw new Error('The closing segment has no subpath start.');
    result.segments.splice(index, 0, {
      type: 'line',
      to: lerp(start, result.segments[first].to, t),
    });
  } else throw new Error('Choose a drawable segment to split.');
  return { path: result, segment: index };
}

export function deletePathNode(path, index) {
  const result = validatePath(path),
    segment = segmentAt(result, index);
  if (segment.type === 'close') throw new Error('Choose an anchor to delete.');
  let first = index,
    last = index + 1;
  while (first > 0 && result.segments[first].type !== 'move') first--;
  while (last < result.segments.length && result.segments[last].type !== 'move') last++;
  if (result.segments.slice(first, last).filter((item) => item.to).length <= 2)
    throw new Error('A subpath must retain at least two anchors.');
  if (segment.type === 'move') {
    const following = result.segments[index + 1];
    if (!following?.to || following.type === 'move')
      throw new Error('A subpath must retain its starting anchor.');
    result.segments.splice(index, 2, { type: 'move', to: following.to });
  } else result.segments.splice(index, 1);
  return { path: validatePath(result), segment: Math.min(index, result.segments.length - 1) };
}

export function convertPathNode(path, index, type) {
  const result = validatePath(path),
    segment = segmentAt(result, index);
  if (!['line', 'cubic'].includes(type) || !['line', 'cubic'].includes(segment.type))
    throw new Error('Choose a line or curve segment to convert.');
  if (type === 'line') result.segments[index] = { type, to: segment.to };
  else if (segment.type !== 'cubic') {
    const start = startAt(result, index);
    result.segments[index] = {
      type,
      to: segment.to,
      control1: lerp(start, segment.to, 1 / 3),
      control2: lerp(start, segment.to, 2 / 3),
    };
  }
  return result;
}
