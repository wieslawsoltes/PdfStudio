import {
  PDFArray,
  PDFDict,
  PDFHexString,
  PDFName,
  PDFNull,
  PDFNumber,
  PDFRef,
  PDFStream,
  PDFString,
} from 'pdf-lib';

import { MAX_PAGES } from './model.js';

const key = (name) => PDFName.of(name);
const error = (message) => {
  throw new Error(`Cannot preserve PDF page labels: ${message}`);
};

/** Preserve each original physical page's label while permuting a complete
 * original PDF. Call before changing /Pages /Kids, with zero-based source indices.
 *
 * The validated tree is replaced once, with a flat /Nums tree and a cloned label
 * dictionary per destination page. The original tree and label dictionaries are
 * never edited. Unknown label-dictionary entries, their raw referenced objects,
 * prefix encodings, and unknown root-tree entries are retained.
 *
 * Missing /PageLabels remains missing. A sparse existing tree keeps the blank
 * labels before its first explicit range, matching PDF.js, rather than guessing
 * a decimal style. Missing /S always means prefix-only, and missing /St means 1.
 *
 * Validation and output-size planning happen before the single catalog write;
 * malformed trees, unsafe numeric values, cycles and resource limits fail without
 * changing catalog entries or registering indirect objects. This does not rewrite
 * printed page numbers or implement partial-document/extraction semantics.
 *
 * PDF 32000-1:2008 sections 7.9.7 (number trees) and 12.4.2 (page labels).
 * https://opensource.adobe.com/dc-acrobat-sdk-docs/pdfstandards/PDF32000_2008.pdf
 */
export function reorderPageLabels(
  pdf,
  originalIndices,
  { maxPages = MAX_PAGES, maxDepth = 32, maxNodes = 4096, maxOutputBytes = 16 * 1024 * 1024 } = {},
) {
  for (const [name, value] of Object.entries({ maxPages, maxDepth, maxNodes, maxOutputBytes }))
    if (!Number.isSafeInteger(value) || value < 1) error(`${name} must be a positive integer.`);
  const count = pdf.getPageCount();
  if (!Number.isSafeInteger(count) || count < 1 || count > maxPages)
    error(`the document must contain 1–${maxPages} pages.`);
  if (
    !Array.isArray(originalIndices) ||
    originalIndices.length !== count ||
    originalIndices.some((index) => !Number.isSafeInteger(index) || index < 0 || index >= count) ||
    new Set(originalIndices).size !== count
  )
    error('the page order must be a complete permutation of the original pages.');
  if (originalIndices.every((index, destination) => index === destination)) return false;

  const { context } = pdf;
  const resolve = (raw, description) => {
    const seen = new Set();
    while (raw instanceof PDFRef) {
      if (seen.size >= maxDepth || seen.has(raw.toString()))
        error(`${description} contains a reference cycle or exceeds the depth limit.`);
      seen.add(raw.toString());
      raw = context.lookup(raw);
      if (raw == null) error(`${description} contains a dangling reference.`);
    }
    return raw === PDFNull ? undefined : raw;
  };
  const get = (dictionary, name) => resolve(dictionary.get(key(name), true), `/${name}`);
  const integer = (raw, description, minimum = 0) => {
    const value = resolve(raw, description);
    if (
      !(value instanceof PDFNumber) ||
      !Number.isSafeInteger(value.asNumber()) ||
      value.asNumber() < minimum
    )
      error(`${description} must be a safe integer of at least ${minimum}.`);
    return value.asNumber();
  };
  const root = get(pdf.catalog, 'PageLabels');
  if (root == null) return false;
  if (!(root instanceof PDFDict)) error('/PageLabels must be a number-tree dictionary.');

  // Audit only direct objects. Unknown indirect entries retain their references
  // unchanged and cannot amplify or recurse when the cloned dictionary is saved.
  const directSizes = new Map();
  const activeDirect = new Set();
  let directObjects = 0;
  const directSize = (object, depth = 0) => {
    if (depth > maxDepth || activeDirect.has(object))
      error('direct label data contains a cycle or exceeds the depth limit.');
    if (directSizes.has(object)) return directSizes.get(object);
    if (++directObjects > maxNodes * 16) error('direct label data exceeds the object limit.');
    if (object instanceof PDFStream)
      error('a label dictionary contains an unsupported inline stream.');
    activeDirect.add(object);
    let size;
    if (object instanceof PDFDict) {
      size = 5;
      for (const [name, value] of object.entries())
        size += name.sizeInBytes() + directSize(value, depth + 1) + 2;
    } else if (object instanceof PDFArray) {
      size = 3;
      for (let index = 0; index < object.size(); index++)
        size += directSize(object.get(index), depth + 1) + 1;
    } else if (typeof object?.sizeInBytes === 'function') size = object.sizeInBytes();
    else error('a label contains an invalid PDF object.');
    activeDirect.delete(object);
    if (!Number.isSafeInteger(size) || size > maxOutputBytes)
      error('label data exceeds the output-size limit.');
    directSizes.set(object, size);
    return size;
  };

  const labels = new Map();
  const inspectLabel = (raw) => {
    const dictionary = resolve(raw, 'page-label value');
    if (!(dictionary instanceof PDFDict)) error('a page-label value must be a dictionary.');
    if (labels.has(dictionary)) return labels.get(dictionary);
    const type = get(dictionary, 'Type');
    if (type != null && (!(type instanceof PDFName) || type.decodeText() !== 'PageLabel'))
      error('a page-label dictionary has an unsupported /Type.');
    const style = get(dictionary, 'S');
    if (
      style != null &&
      (!(style instanceof PDFName) || !['D', 'R', 'r', 'A', 'a'].includes(style.decodeText()))
    )
      error('a page-label dictionary has an unsupported numbering style.');
    const prefix = get(dictionary, 'P');
    if (prefix != null && !(prefix instanceof PDFString) && !(prefix instanceof PDFHexString))
      error('a page-label prefix must be a PDF text string.');
    const start = get(dictionary, 'St');
    const label = {
      dictionary,
      numbered: style != null,
      start: start == null ? 1 : integer(start, '/St', 1),
      bytes: directSize(dictionary),
    };
    labels.set(dictionary, label);
    return label;
  };

  const ranges = [];
  const visited = new Set();
  const visit = (raw, depth = 0) => {
    if (depth > maxDepth || visited.size >= maxNodes)
      error('the number tree exceeds its traversal limits.');
    const node = resolve(raw, 'number-tree node');
    if (!(node instanceof PDFDict)) error('a number-tree node must be a dictionary.');
    if (visited.has(node)) error('the number tree contains a cycle or shared child.');
    visited.add(node);
    const nums = get(node, 'Nums');
    const kids = get(node, 'Kids');
    if ((nums != null) === (kids != null))
      error('a number-tree node must contain exactly one of /Nums and /Kids.');
    const firstRange = ranges.length;
    if (nums != null) {
      if (!(nums instanceof PDFArray) || nums.size() % 2 || nums.size() > count * 2)
        error('/Nums must contain bounded key/dictionary pairs.');
      for (let index = 0; index < nums.size(); index += 2) {
        const page = integer(nums.get(index), 'page-label range index');
        if (
          page >= count ||
          ranges.length >= count ||
          (ranges.length && ranges.at(-1).page >= page)
        )
          error('range indices must be unique, increasing, and inside the original document.');
        ranges.push({ page, ...inspectLabel(nums.get(index + 1)) });
      }
    } else {
      if (!(kids instanceof PDFArray) || !kids.size() || kids.size() > maxNodes)
        error('/Kids must contain a bounded nonempty child array.');
      for (let index = 0; index < kids.size(); index++) {
        const child = kids.get(index);
        if (!(child instanceof PDFRef)) error('/Kids entries must be indirect references.');
        visit(child, depth + 1);
      }
    }
    const limits = get(node, 'Limits');
    if (depth > 0 && limits == null) error('a non-root number-tree node is missing /Limits.');
    if (depth > 0 && firstRange === ranges.length) error('a non-root number-tree node is empty.');
    if (limits != null) {
      if (!(limits instanceof PDFArray) || limits.size() !== 2 || firstRange === ranges.length)
        error('/Limits must describe a nonempty subtree.');
      if (
        integer(limits.get(0), '/Limits minimum') !== ranges[firstRange].page ||
        integer(limits.get(1), '/Limits maximum') !== ranges.at(-1).page
      )
        error('/Limits disagrees with the actual subtree range indices.');
    }
  };
  visit(root);

  // Keep sparse leading labels empty, as in PDF.js, without inheriting a later
  // range's style or prefix backwards. No label text is generated or re-encoded.
  const blank = {
    page: 0,
    dictionary: PDFDict.withContext(context),
    numbered: false,
    start: 1,
    bytes: 5,
  };
  const effective = [];
  let rangeIndex = 0;
  let current = blank;
  for (let original = 0; original < count; original++) {
    if (ranges[rangeIndex]?.page === original) current = ranges[rangeIndex++];
    const start = current.start + original - current.page;
    if (current.numbered && !Number.isSafeInteger(start))
      error('the effective /St value exceeds safe integer precision.');
    effective.push({ ...current, effectiveStart: start });
  }
  const replacement = root.clone(context);
  for (const name of ['Nums', 'Kids', 'Limits']) replacement.delete(key(name));
  let outputBytes = directSize(replacement) + 16;
  const nums = PDFArray.withContext(context);
  for (const [destination, original] of originalIndices.entries()) {
    const label = effective[original];
    // Include enough space for a newly materialized /St and index, before any
    // output allocation proportional to an untrusted prefix/extension value.
    outputBytes += label.bytes + 64;
    if (outputBytes > maxOutputBytes) error('reordered labels exceed the output-size limit.');
    const dictionary = label.dictionary.clone(context);
    if (label.numbered) dictionary.set(key('St'), PDFNumber.of(label.effectiveStart));
    nums.push(PDFNumber.of(destination));
    nums.push(dictionary);
  }
  replacement.set(key('Nums'), nums);
  pdf.catalog.set(key('PageLabels'), replacement);
  return true;
}
