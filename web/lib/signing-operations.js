import { DOCUSIGN_API, planDocuSignOperation } from './docusign.js';
import { download, safeFilename } from './storage.js';

const encoder = new TextEncoder();
export const SIGNING_OPERATION_LIMITS = Object.freeze({
  jsonBytes: 256 * 1024,
  fileBytes: 32 * 1024 * 1024,
  files: 8,
  responseBytes: 64 * 1024 * 1024,
  previewCharacters: 16000,
  resultCharacters: 32000,
});
const secretKeys = new Set([
  'authorization',
  'callerauthorization',
  'userauthorization',
  'authorizationcode',
  'accesstoken',
  'refreshtoken',
  'idtoken',
  'resourcetoken',
  'locktoken',
  'accesscode',
  'activationaccesscode',
  'apikey',
  'privatekey',
  'hmac',
  'forgottenpasswordinfo',
  'tokenizedcard',
]);
function secretKey(key) {
  const normalized = key.replace(/[_-]/g, '').toLowerCase();
  return (
    secretKeys.has(normalized) ||
    normalized.endsWith('password') ||
    normalized.endsWith('secret') ||
    /^forgottenpasswordanswer\d+$/.test(normalized)
  );
}
const label = (value) => value.replace(/_/g, ' · ').replace(/([a-z])([A-Z])/g, '$1 $2');
const clone = (value) => structuredClone(value);
const entries = Object.entries(DOCUSIGN_API.operations).map(([id, operation]) => ({
  id,
  label: label(id),
  method: operation.method,
  path: operation.path,
  tags: operation.tags,
  writes: !['GET', 'HEAD', 'OPTIONS'].includes(operation.method),
}));
const groups = [...new Set(entries.flatMap((entry) => entry.tags))].sort().map((name) => ({
  name,
  label: label(name),
  count: entries.filter((entry) => entry.tags.includes(name)).length,
}));
function operation(id) {
  if (!Object.hasOwn(DOCUSIGN_API.operations, id))
    throw new Error('Choose a service operation from the pinned catalog.');
  return DOCUSIGN_API.operations[id];
}
function selectedAccount(client) {
  const state = client.snapshot();
  const account = state.accounts?.find((account) => account.accountId === state.accountId);
  return {
    state,
    account,
    key: JSON.stringify([state.connected, state.environment, state.accountId, account?.baseUri]),
  };
}
function boundedJson(text) {
  if (encoder.encode(text).length > SIGNING_OPERATION_LIMITS.jsonBytes)
    throw new Error(
      'The request JSON exceeds 256 KB. Use a binary or multipart upload for large documents.',
    );
  try {
    return JSON.parse(text);
  } catch {
    throw new Error('Enter a valid JSON request body.');
  }
}
function redacted(source) {
  const budget = { count: 0, jsonCharacters: 0, truncated: false };
  function omitted(message = '[preview limit]') {
    budget.truncated = true;
    return message;
  }
  function visit(value, depth) {
    if (++budget.count > 2000 || depth > 16) return omitted();
    if (typeof value === 'string') {
      // Multipart text fields and provider responses may themselves contain JSON.
      // Inspect it before shortening strings so embedded credential values cannot
      // bypass the same key rules. The original transport value remains untouched.
      if (/^[\s]*[\[{\"]/.test(value)) {
        if (budget.jsonCharacters + value.length > SIGNING_OPERATION_LIMITS.jsonBytes)
          return omitted('[embedded JSON exceeds preview limit]');
        budget.jsonCharacters += value.length;
        try {
          return JSON.stringify(visit(JSON.parse(value), depth + 1));
        } catch {
          return omitted('[unparsed JSON text omitted]');
        }
      }
      if (value.length > 2000) {
        budget.truncated = true;
        return `${value.slice(0, 2000)}…`;
      }
      return value;
    }
    if (Array.isArray(value)) {
      if (value.length > 100) budget.truncated = true;
      return value.slice(0, 100).map((item) => visit(item, depth + 1));
    }
    if (value && typeof value === 'object') {
      const fields = Object.entries(value);
      if (fields.length > 200) budget.truncated = true;
      return Object.fromEntries(
        fields
          .slice(0, 200)
          .map(([key, item]) => [key, secretKey(key) ? '[redacted]' : visit(item, depth + 1)]),
      );
    }
    return value;
  }
  const value = visit(source, 0);
  return { value, truncated: budget.truncated };
}
function schemaFor(value) {
  if (value?.$ref?.startsWith('#/definitions/'))
    return DOCUSIGN_API.schemas[value.$ref.slice(14)] || {};
  return value || {};
}
function schemaFields(schema) {
  const value = schemaFor(schema);
  return Object.entries(value.properties || {}).map(([name, definition]) => ({
    name,
    type: definition.type || definition.$ref?.split('/').at(-1) || 'object',
    required: (value.required || []).includes(name),
  }));
}
function mime(value) {
  if (!/^[\w!#$&^.+-]+\/[\w!#$&^.+-]+(?:\s*;\s*charset=[\w-]+)?$/i.test(value))
    throw new Error('Use a MIME type such as application/pdf, image/png or application/json.');
  return value;
}
function digest(bytes) {
  return globalThis.crypto.subtle
    .digest('SHA-256', bytes)
    .then((hash) =>
      [...new Uint8Array(hash)].map((byte) => byte.toString(16).padStart(2, '0')).join(''),
    );
}

/** Full pinned eSignature catalog with an explicit preview/execute boundary.
 * Files, prepared transport bodies and full results remain transient and private.
 * OAuth headers are exclusively owned by the connected DocuSignClient. */
export class SigningOperations {
  #files = new Map();
  #prepared = null;
  #result = null;
  #controller = null;
  #revision = 0;
  #sequence = 0;
  #accountKey = '';
  #pickerCancel = null;
  constructor({ client, onChange = () => {}, downloadImpl = download } = {}) {
    if (!client?.snapshot)
      throw new Error('SigningOperations requires a connected-service client interface.');
    this.client = client;
    this.onChange = onChange;
    this.download = downloadImpl;
    this.draft = {
      search: '',
      group: '',
      access: 'all',
      listPage: '0',
      operationId: '',
      path: {},
      query: {},
      bodyMode: 'none',
      bodyText: '{}',
      contentType: 'application/octet-stream',
      responseType: 'json',
      fileField: 'file',
      schemaSearch: '',
      schemaPage: '0',
    };
    this.busy = false;
    this.status = '';
    this.error = '';
    this.#accountKey = selectedAccount(client).key;
  }
  reset() {
    this.#pickerCancel?.();
    this.#controller?.abort();
    this.#controller = null;
    this.busy = false;
    this.#prepared = null;
    this.#result = null;
    this.#files.clear();
    ++this.#revision;
    this.draft.path = {};
    this.draft.query = {};
    this.draft.bodyText = '{}';
    this.status = '';
    this.error = '';
    this.#accountKey = selectedAccount(this.client).key;
  }
  #syncAccount() {
    const current = selectedAccount(this.client);
    if (current.key !== this.#accountKey) this.reset();
    return current;
  }
  #changed() {
    this.#pickerCancel?.();
    this.#prepared = null;
    ++this.#revision;
    this.error = '';
    this.onChange();
  }
  #editable() {
    if (this.busy) throw new Error('Wait for or cancel the current service request.');
  }
  #fingerprint() {
    const { operationId, path, query, bodyMode, bodyText, contentType, responseType } = this.draft;
    return JSON.stringify({
      operationId,
      path,
      query,
      bodyMode,
      bodyText,
      contentType,
      responseType,
      files: [...this.#files].map(([id, file]) => [id, file.field, file.sha256]),
    });
  }
  option(key, value) {
    this.#editable();
    const local = ['search', 'group', 'access', 'listPage', 'schemaSearch', 'schemaPage'];
    if (
      !local.includes(key) &&
      !['bodyMode', 'bodyText', 'contentType', 'responseType', 'fileField'].includes(key)
    )
      throw new Error('Unknown service-tool option.');
    value = String(value);
    const limit = key === 'bodyText' ? SIGNING_OPERATION_LIMITS.jsonBytes : 4000;
    if (encoder.encode(value).length > limit)
      throw new Error('The service-tool field exceeds its size limit.');
    if (key === 'bodyMode' && !['none', 'json', 'binary', 'multipart'].includes(value))
      throw new Error('Choose a request-body format.');
    if (key === 'responseType' && !['json', 'bytes'].includes(value))
      throw new Error('Choose a JSON or binary response.');
    if (key === 'access' && !['all', 'read', 'write'].includes(value))
      throw new Error('Choose all, read or write operations.');
    if (['listPage', 'schemaPage'].includes(key) && !/^\d{1,5}$/.test(value))
      throw new Error('Invalid service-tool list page.');
    if (key === 'group' && value && !groups.some((group) => group.name === value))
      throw new Error('Unknown catalog group.');
    this.draft[key] = value;
    if (['search', 'group', 'access'].includes(key)) this.draft.listPage = '0';
    if (key === 'schemaSearch') this.draft.schemaPage = '0';
    if (local.includes(key)) this.onChange();
    else this.#changed();
  }
  select(id) {
    this.#editable();
    const item = operation(id);
    this.#files.clear();
    this.#result = null;
    const binary = item.consumes.find(
      (type) => !type.includes('json') && !type.includes('multipart'),
    );
    const multipart =
      item.consumes.includes('multipart/form-data') ||
      item.parameters.some((parameter) => parameter.in === 'formData');
    this.draft = {
      ...this.draft,
      operationId: id,
      path: {},
      query: {},
      bodyText: '{}',
      bodyMode: multipart
        ? 'multipart'
        : binary
          ? 'binary'
          : item.parameters.some((parameter) => parameter.in === 'body')
            ? 'json'
            : 'none',
      contentType: binary || 'application/octet-stream',
      responseType:
        item.produces.some((type) => !type.includes('json')) ||
        Object.entries(item.responses).some(
          ([status, response]) => status.startsWith('2') && response.schema?.type === 'file',
        )
          ? 'bytes'
          : 'json',
      fileField:
        item.parameters.find(
          (parameter) => parameter.in === 'formData' && parameter.type === 'file',
        )?.name || 'file',
      schemaSearch: '',
      schemaPage: '0',
    };
    this.status = '';
    this.#changed();
  }
  parameter(location, name, value) {
    this.#editable();
    const item = operation(this.draft.operationId);
    if (
      !['path', 'query'].includes(location) ||
      name === 'accountId' ||
      !item.parameters.some((parameter) => parameter.in === location && parameter.name === name)
    )
      throw new Error(
        'Choose a declared path or query parameter; account identity comes from the connection.',
      );
    value = String(value);
    if (encoder.encode(value).length > 4000 || /[\u0000-\u001f\u007f]/.test(value))
      throw new Error('Parameter values must be bounded text without control characters.');
    if (value === '') delete this.draft[location][name];
    else this.draft[location][name] = value;
    this.#changed();
  }
  insertSchemaField(name) {
    this.#editable();
    const schema = schemaFor(
      operation(this.draft.operationId).parameters.find((parameter) => parameter.in === 'body')
        ?.schema,
    );
    if (!Object.hasOwn(schema.properties || {}, name))
      throw new Error('Choose a property from the request schema.');
    const current = boundedJson(this.draft.bodyText);
    if (!current || Array.isArray(current) || typeof current !== 'object')
      throw new Error('The request body must be a JSON object to insert a property.');
    if (Object.hasOwn(current, name))
      throw new Error('This property is already in the request body.');
    const definition = schemaFor(schema.properties[name]);
    const value =
      definition.type === 'array'
        ? []
        : definition.type === 'boolean'
          ? false
          : ['number', 'integer'].includes(definition.type)
            ? 0
            : definition.type === 'object' || definition.properties
              ? {}
              : '';
    this.option('bodyText', JSON.stringify({ ...current, [name]: value }, null, 2));
  }
  async attach(file, field = this.draft.fileField) {
    this.#editable();
    operation(this.draft.operationId);
    field = String(field).trim();
    if (!field || encoder.encode(field).length > 128 || /[\u0000-\u001f\u007f]/.test(field))
      throw new Error('Enter a multipart field name of 1–128 bytes.');
    if (!file || file.size <= 0 || file.size > SIGNING_OPERATION_LIMITS.fileBytes)
      throw new Error('Choose a nonempty file up to 32 MB.');
    const revision = this.#revision,
      binding = this.#syncAccount().key;
    const bytes = new Uint8Array(await file.arrayBuffer());
    if (!bytes.length || bytes.length > SIGNING_OPERATION_LIMITS.fileBytes)
      throw new Error('The selected file exceeds 32 MB.');
    const sha256 = await digest(bytes);
    if (revision !== this.#revision || binding !== this.#syncAccount().key)
      throw new Error('The selected operation or account changed while loading the file.');
    if (
      this.#files.size >= SIGNING_OPERATION_LIMITS.files ||
      [...this.#files.values()].reduce((sum, file) => sum + file.bytes.length, 0) + bytes.length >
        SIGNING_OPERATION_LIMITS.fileBytes
    )
      throw new Error('A request can contain up to eight files totaling 32 MB.');
    const id = `file-${++this.#sequence}`;
    this.#files.set(id, {
      bytes,
      field,
      sha256,
      name: safeFilename(String(file.name || 'Upload.bin')).slice(0, 180),
      type: file.type || 'application/octet-stream',
    });
    this.#changed();
    return id;
  }
  removeFile(id) {
    this.#editable();
    if (!this.#files.delete(id)) throw new Error('This staged upload no longer exists.');
    this.#changed();
  }
  async pickFile() {
    try {
      this.#editable();
      if (!globalThis.document?.createElement)
        throw new Error('File selection is unavailable in this host.');
      this.#pickerCancel?.();
      const binding = this.#syncAccount().key,
        revision = this.#revision,
        id = this.draft.operationId,
        input = document.createElement('input');
      input.type = 'file';
      input.hidden = true;
      // Opening the chooser is synchronous to retain browser user activation;
      // the returned promise settles only after selection and attach complete.
      return await new Promise((resolve, reject) => {
        let finished = false,
          cleaned = false;
        const cleanup = () => {
          if (cleaned) return;
          cleaned = true;
          input.onchange = null;
          input.oncancel = null;
          if (this.#pickerCancel === cancel) this.#pickerCancel = null;
          input.remove?.();
        };
        const finish = (error, result) => {
          if (finished) return;
          finished = true;
          cleanup();
          if (error) reject(error);
          else resolve(result);
        };
        const cancel = () => finish(new DOMException('File selection cancelled.', 'AbortError'));
        this.#pickerCancel = cancel;
        input.oncancel = cancel;
        input.onchange = () => {
          if (cleaned) return;
          const file = input.files?.[0];
          cleanup();
          if (
            !file ||
            binding !== this.#syncAccount().key ||
            revision !== this.#revision ||
            id !== this.draft.operationId
          ) {
            cancel();
            return;
          }
          this.attach(file).then(
            (result) => finish(null, result),
            (error) => finish(error),
          );
        };
        try {
          document.body?.append(input);
          input.click();
        } catch (error) {
          finish(error);
        }
      });
    } catch (error) {
      if (error?.name !== 'AbortError' && error?.kind !== 'cancelled') {
        this.error = String(error?.message || error);
        this.onChange();
      }
      throw error;
    }
  }
  #body(item) {
    const { bodyMode, bodyText, contentType } = this.draft;
    if (
      bodyMode !== 'multipart' &&
      item.parameters.some((parameter) => parameter.in === 'formData' && parameter.required)
    )
      throw new Error('This operation requires its declared multipart form fields.');
    const required = item.parameters.some(
      (parameter) => parameter.in === 'body' && parameter.required,
    );
    if (bodyMode === 'none') {
      if (
        required ||
        item.parameters.some((parameter) => parameter.in === 'formData' && parameter.required)
      )
        throw new Error('This operation requires a request body.');
      return { body: undefined, description: 'No request body', bodyBytes: 0 };
    }
    if (bodyMode === 'json') {
      const data = boundedJson(bodyText),
        body = JSON.stringify(data),
        preview = redacted(data);
      return {
        body,
        contentType: 'application/json',
        description: JSON.stringify(preview.value, null, 2),
        truncated: preview.truncated,
        bodyBytes: encoder.encode(body).length,
      };
    }
    if (bodyMode === 'binary') {
      if (this.#files.size !== 1)
        throw new Error('A binary request requires exactly one attached file.');
      const file = [...this.#files.values()][0];
      return {
        body: file.bytes.slice(),
        contentType: mime(contentType),
        description: `Binary file: ${file.name}\nSHA-256: ${file.sha256}`,
        bodyBytes: file.bytes.length,
      };
    }
    const parts = boundedJson(bodyText);
    if (!parts || Array.isArray(parts) || typeof parts !== 'object')
      throw new Error('Multipart text parts must be a JSON object mapping field names to values.');
    const form = new FormData();
    let bodyBytes = 0;
    for (const [name, value] of Object.entries(parts)) {
      if (!name || encoder.encode(name).length > 128 || /[\u0000-\u001f\u007f]/.test(name))
        throw new Error('Invalid multipart field name.');
      const text = typeof value === 'string' ? value : JSON.stringify(value);
      form.append(name, text);
      bodyBytes += encoder.encode(text).length;
    }
    for (const file of this.#files.values()) {
      form.append(file.field, new Blob([file.bytes], { type: file.type }), file.name);
      bodyBytes += file.bytes.length;
    }
    for (const parameter of item.parameters.filter(
      (parameter) => parameter.in === 'formData' && parameter.required,
    ))
      if (!form.has(parameter.name))
        throw new Error(`This operation requires multipart field ${parameter.name}.`);
    if (required && ![...form.keys()].length)
      throw new Error('Attach a file or supply the required multipart body.');
    const preview = redacted(parts);
    return {
      body: form,
      description: `Multipart text parts:\n${JSON.stringify(preview.value, null, 2)}\n${this.#files.size} attached file(s). Browser supplies the boundary.`,
      truncated: preview.truncated,
      bodyBytes,
    };
  }
  preview() {
    this.#editable();
    const { state, account, key } = this.#syncAccount();
    if (!state.connected || !account)
      throw new Error('Connect and select a DocuSign account before preparing a request.');
    const item = operation(this.draft.operationId),
      payload = this.#body(item);
    for (const location of ['path', 'query'])
      for (const [name, value] of Object.entries(this.draft[location])) {
        if (
          name === 'accountId' ||
          !item.parameters.some((parameter) => parameter.in === location && parameter.name === name)
        )
          throw new Error(
            'Only declared parameters are allowed; account identity is fixed by the connection.',
          );
        if (
          typeof value !== 'string' ||
          encoder.encode(value).length > 4000 ||
          /[\u0000-\u001f\u007f]/.test(value)
        )
          throw new Error('Invalid service request parameter.');
      }
    for (const parameter of item.parameters.filter(
      (parameter) => parameter.in === 'query' && parameter.required,
    ))
      if (!Object.hasOwn(this.draft.query, parameter.name))
        throw new Error(`Enter the required query parameter ${parameter.name}.`);
    const options = {
      path: clone(this.draft.path),
      query: clone(this.draft.query),
      body: payload.body,
      contentType: payload.contentType,
      responseType: this.draft.responseType,
    };
    const request = planDocuSignOperation(
      account.baseUri,
      account.accountId,
      this.draft.operationId,
      options,
    );
    if (request.url.length > 16000) throw new Error('The planned URL exceeds 16,000 characters.');
    const id = `request-${++this.#sequence}`;
    const data = {
      id,
      operationId: this.draft.operationId,
      method: request.method,
      url: request.url,
      accountId: account.accountId,
      accountName: account.name || account.accountName || account.accountId,
      environment: state.environment,
      writes: !['GET', 'HEAD', 'OPTIONS'].includes(request.method),
      parameters: { path: options.path, query: options.query },
      contentType:
        payload.contentType ||
        (payload.body instanceof FormData ? 'multipart/form-data (automatic boundary)' : ''),
      responseType: options.responseType,
      bodyBytes: payload.bodyBytes,
      bodyPreview: payload.description.slice(0, SIGNING_OPERATION_LIMITS.previewCharacters),
      bodyPreviewTruncated:
        !!payload.truncated ||
        payload.description.length > SIGNING_OPERATION_LIMITS.previewCharacters,
      files: [...this.#files].map(([id, file]) => ({
        id,
        field: file.field,
        name: file.name,
        size: file.bytes.length,
        sha256: file.sha256,
      })),
    };
    this.#prepared = {
      data,
      options,
      key,
      revision: this.#revision,
      fingerprint: this.#fingerprint(),
    };
    this.error = '';
    this.status = 'Request prepared. Review the account, route and payload before executing.';
    this.onChange();
    return clone(data);
  }
  async execute(id) {
    this.#editable();
    this.#syncAccount();
    if (typeof this.client.invoke !== 'function')
      throw new Error('This host does not expose service API operations.');
    const prepared = this.#prepared;
    if (
      !prepared ||
      id !== prepared.data.id ||
      prepared.revision !== this.#revision ||
      prepared.fingerprint !== this.#fingerprint() ||
      prepared.key !== selectedAccount(this.client).key
    )
      throw new Error('Prepare and review the current request before executing it.');
    this.#prepared = null;
    this.#result = null;
    this.error = '';
    this.busy = true;
    const controller = new AbortController();
    this.#controller = controller;
    const { data } = prepared;
    this.status = `${data.method} request in progress`;
    this.onChange();
    try {
      const result = await this.client.invoke(data.operationId, {
        ...prepared.options,
        signal: controller.signal,
      });
      if (
        controller.signal.aborted ||
        prepared.key !== selectedAccount(this.client).key ||
        prepared.revision !== this.#revision
      )
        throw new Error('The account or request changed; this response was discarded.');
      let bytes,
        contentType,
        filename,
        preview,
        previewTruncated = false;
      if (prepared.options.responseType === 'bytes') {
        bytes = new Uint8Array(result.bytes);
        contentType = result.contentType || 'application/octet-stream';
        filename = safeFilename(result.filename || `${data.operationId}.bin`);
        preview = `${filename}\n${bytes.byteLength.toLocaleString()} bytes · ${contentType}`;
      } else {
        const serialized = JSON.stringify(result, null, 2);
        bytes = encoder.encode(serialized);
        contentType = 'application/json';
        filename = `${safeFilename(data.operationId)}.json`;
        const display = redacted(result);
        preview = JSON.stringify(display.value, null, 2);
        previewTruncated = display.truncated;
      }
      if (bytes.byteLength > SIGNING_OPERATION_LIMITS.responseBytes)
        throw new Error('The service result exceeds the 64 MB transient result limit.');
      this.#result = {
        bytes,
        contentType,
        filename,
        key: prepared.key,
        data: {
          operationId: data.operationId,
          filename,
          contentType,
          size: bytes.byteLength,
          preview: preview.slice(0, SIGNING_OPERATION_LIMITS.resultCharacters),
          truncated: previewTruncated || preview.length > SIGNING_OPERATION_LIMITS.resultCharacters,
        },
      };
      this.status = 'Request completed. The result is available for review or download.';
      return clone(this.#result.data);
    } catch (error) {
      if (prepared.key === selectedAccount(this.client).key && this.#controller === controller) {
        this.error = String(error.message || error).slice(0, 2000);
        this.status = data.writes
          ? 'The write request ended. Check the service state before preparing a retry.'
          : 'The request ended without a retained result.';
      }
      throw error;
    } finally {
      if (this.#controller === controller) {
        this.#controller = null;
        this.busy = false;
      }
      this.onChange();
    }
  }
  cancel() {
    this.#controller?.abort();
    this.#controller = null;
    this.busy = false;
    this.#prepared = null;
    ++this.#revision;
    this.status =
      'Request cancelled locally. A submitted change may already have reached DocuSign.';
    this.onChange();
  }
  downloadResult() {
    this.#syncAccount();
    const result = this.#result;
    if (!result || result.key !== selectedAccount(this.client).key)
      throw new Error('Run a request before downloading its result.');
    this.download(new Blob([result.bytes], { type: result.contentType }), result.filename);
  }
  clearResult() {
    this.#result = null;
    this.status = '';
    this.error = '';
    this.onChange();
  }
  snapshot() {
    const { state, account } = this.#syncAccount();
    const query = this.draft.search.toLocaleLowerCase().trim();
    const filtered = entries.filter(
      (entry) =>
        (!this.draft.group || entry.tags.includes(this.draft.group)) &&
        (this.draft.access === 'all' || entry.writes === (this.draft.access === 'write')) &&
        (!query ||
          `${entry.id} ${entry.label} ${entry.path} ${entry.tags.join(' ')}`
            .toLocaleLowerCase()
            .includes(query)),
    );
    const page = Math.min(
      Number(this.draft.listPage) || 0,
      Math.max(0, Math.ceil(filtered.length / 12) - 1),
    );
    const item = this.draft.operationId ? operation(this.draft.operationId) : null;
    const body = item?.parameters.find((parameter) => parameter.in === 'body');
    const allFields = schemaFields(body?.schema).filter((field) =>
      field.name.toLowerCase().includes(this.draft.schemaSearch.toLowerCase()),
    );
    const schemaPage = Math.min(
      Number(this.draft.schemaPage) || 0,
      Math.max(0, Math.ceil(allFields.length / 12) - 1),
    );
    return {
      catalogCount: DOCUSIGN_API.operationCount,
      catalogVersion: DOCUSIGN_API.version,
      groups,
      available: typeof this.client.invoke === 'function',
      connected: !!state.connected,
      accountId: state.accountId || '',
      accountName: account?.name || account?.accountName || '',
      draft: clone(this.draft),
      operations: filtered.slice(page * 12, (page + 1) * 12),
      total: filtered.length,
      page,
      selected: item
        ? {
            id: this.draft.operationId,
            ...clone(item),
            label: label(this.draft.operationId),
            writes: !['GET', 'HEAD', 'OPTIONS'].includes(item.method),
            schemaName: body?.schema?.$ref?.split('/').at(-1) || '',
            schemaFields: allFields.slice(schemaPage * 12, (schemaPage + 1) * 12),
            schemaTotal: allFields.length,
            schemaPage,
          }
        : null,
      files: [...this.#files].map(([id, file]) => ({
        id,
        field: file.field,
        name: file.name,
        size: file.bytes.length,
        sha256: file.sha256,
      })),
      preview: this.#prepared ? clone(this.#prepared.data) : null,
      result: this.#result ? clone(this.#result.data) : null,
      busy: this.busy,
      status: this.status,
      error: this.error,
    };
  }
}
