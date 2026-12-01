import { isEdited } from './model.js';
import { download, safeFilename } from './storage.js';
import { LocalSigningWorkspace } from './local-signing.js';
import { buildTextStory, storyDraft, searchReplacement, TEXT_TOOLS_DRAFT } from './text-tools.js';
import { calculationFromDraft, fieldOptions, formatCalculation } from './form-tools.js';

const DEFAULT_DRAFT = Object.freeze({
  preflightProfile: 'general',
  productionPages: '',
  boxInset: '18',
  boxKind: 'trim',
  labelStyle: 'D',
  labelPrefix: '',
  labelStart: '1',
  xmp: '',
  sanitizeJavascript: true,
  sanitizeExternal: false,
  sanitizeAttachments: false,
  sanitizeMetadata: false,
  sanitizeComments: false,
  sanitizeThumbnails: true,
  sanitizePrivate: false,
  print: true,
  highQualityPrint: true,
  copy: true,
  modify: false,
  annotate: true,
  fillForms: true,
  assemble: false,
  encryptMetadata: true,
  displayTitle: true,
  readingDirection: 'L2R',
  printScaling: false,
  duplex: 'Simplex',
  layerName: '',
  layerConfigName: '',
  documentLanguage: 'en',
  searchText: '',
  searchReplacement: '',
  searchCase: false,
  searchWholeWord: false,
  storyText: '',
  storyPages: '',
  storyLeft: '36',
  storyBottom: '36',
  storyWidth: '500',
  storyHeight: '700',
  storySize: '12',
  storyLineSpacing: '1.2',
  storyParagraphSpacing: '6',
  storyFont: '',
  storyWritingMode: 'horizontal',
  storyOrientation: 'mixed',
  storyAlignment: 'start',
  storyOverflow: 'error',
  storyFramesJSON: '',
  certReason: '',
  certLocation: '',
  certName: '',
  tsaUrl: '',
  officeFormat: 'docx',
  officePages: 'all',
  officeTables: '[]',
  formField: '',
  formRename: '',
  formTooltip: '',
  formMapping: '',
  formRequired: false,
  formReadOnly: false,
  formNoExport: false,
  formMultiline: false,
  formPassword: false,
  formMaxLength: '',
  formAlignment: 'left',
  formFontSize: '',
  formColor: '',
  formDefaultValue: '',
  formOptions: '',
  formCalculationKind: 'sum',
  formInputs: '',
  formExpression: '',
  formPrecision: '2',
  formEmptyZero: true,
  xfaSynchronize: true,
  formDataFormat: 'xfdf',
  formDataScope: 'all',
  formDataIgnoreUnknown: false,
});

export function pageRange(value, count, current = 0) {
  if (
    !Number.isSafeInteger(count) ||
    count < 1 ||
    count > 10000 ||
    !Number.isSafeInteger(current) ||
    current < 0 ||
    current >= count
  )
    throw new Error('The source PDF page range is unavailable. Inspect the document again.');
  if (!String(value || '').trim()) return [current];
  if (String(value).trim().toLowerCase() === 'all')
    return Array.from({ length: count }, (_, i) => i);
  const pages = new Set();
  for (const part of String(value).split(',')) {
    const match = part.trim().match(/^(\d+)(?:\s*-\s*(\d+))?$/);
    if (!match)
      throw new Error('Enter page numbers or ranges, for example 1, 3–5 (using a hyphen), or all.');
    const from = Number(match[1]),
      to = Number(match[2] || match[1]);
    if (
      !Number.isSafeInteger(from) ||
      !Number.isSafeInteger(to) ||
      from < 1 ||
      to < from ||
      to > count
    )
      throw new Error(`Choose pages from 1 to ${count}.`);
    for (let page = from; page <= to; page++) pages.add(page - 1);
  }
  return [...pages].sort((a, b) => a - b);
}

/** Transient task state. Only native edit transactions reach project history.
 * Passwords, identity files and comparison inputs never enter snapshot(). */
export class DocumentToolsWorkspace {
  #secrets = new Map();
  constructor(studio) {
    this.studio = studio;
    this.draft = { ...DEFAULT_DRAFT, ...TEXT_TOOLS_DRAFT };
    this.data = null;
    this.context = null;
    this.epoch = 0;
    this.secretEpoch = 0;
    this.preflight = null;
    this.search = null;
    this.comparison = null;
    this.storyPreview = null;
    this.analysis = null;
    this.officePreview = null;
    this.officeReport = null;
    this.pendingUnlock = [];
    this.unlocking = null;
    this.unlockEpoch = 0;
    this.pendingIdentity = null;
    this.trustedRoots = [];
    this.evidence = { certificatesDer: [], ocspResponsesDer: [], crlsDer: [] };
    this.certificates = new LocalSigningWorkspace({
      processor: studio.processor,
      onChange: () => studio.publish(),
    });
  }
  current() {
    const s = this.studio,
      page = s.page;
    if (!page?.pdfSourceId) throw new Error('Open an existing PDF to use this tool.');
    return {
      document: s.document,
      documentId: s.document.id,
      sourceId: page.pdfSourceId,
      pageId: page.id,
      pageIndex: page.pdfPage,
    };
  }
  unchanged(context) {
    const s = this.studio;
    return (
      s.document === context.document &&
      s.page?.pdfSourceId === context.sourceId &&
      s.page?.id === context.pageId &&
      s.page?.pdfPage === context.pageIndex
    );
  }
  guard(context) {
    if (!this.unchanged(context))
      throw new Error('The selected PDF changed while the tool was working. Run the action again.');
  }
  snapshot() {
    const s = this.studio,
      page = s.page;
    const loaded =
      !!this.context &&
      this.context.document === s.document &&
      this.context.sourceId === page?.pdfSourceId;
    return {
      available: !!page?.pdfSourceId,
      loaded,
      inspectionEpoch: this.epoch,
      editable: loaded && !isEdited(page) && !this.data?.document?.has_signatures,
      documentId: s.document.id,
      sourceId: page?.pdfSourceId || '',
      modelPageId: page?.id || '',
      pageIndex: page?.pdfPage || 0,
      data: loaded ? this.data : null,
      draft: this.draft,
      preflight: loaded ? this.preflight : null,
      search: loaded ? this.search : null,
      comparison: loaded ? this.comparison : null,
      storyPreview: loaded ? this.storyPreview : null,
      analysis: loaded && this.analysis?.page === page?.pdfPage ? this.analysis : null,
      officePreview: loaded ? this.officePreview : null,
      officeReport: loaded ? this.officeReport : null,
      certificates: this.certificates.snapshot(),
      trustedRootCount: this.trustedRoots.length,
      evidenceCount: Object.values(this.evidence).reduce(
        (count, values) => count + values.length,
        0,
      ),
      pendingUnlock: this.pendingUnlock.map(({ file }) => ({ name: file.name, size: file.size })),
      unlockEpoch: this.unlockEpoch,
      secretEpoch: this.secretEpoch,
      pendingIdentity: this.pendingIdentity
        ? { name: this.pendingIdentity.name, size: this.pendingIdentity.size }
        : null,
    };
  }
  option(key, value) {
    const publicPasswordFlag = key === 'formPassword' && typeof value === 'boolean';
    if (
      typeof key !== 'string' ||
      !/^[a-zA-Z][a-zA-Z0-9:_-]{0,127}$/.test(key) ||
      (/password|secret|privateKey/i.test(key) && !publicPasswordFlag)
    )
      throw new Error('This value cannot be stored in a tool draft.');
    if (
      !['string', 'boolean', 'number'].includes(typeof value) ||
      String(value).length > 4 * 1024 * 1024
    )
      throw new Error('Tool option is invalid or too large.');
    if (this.draft[key] === value) return;
    if (key === 'officePages') {
      this.officePreview = this.officeReport = null;
      this.draft.officeTables = '[]';
    }
    this.draft[key] = value;
    this.studio.publish();
  }
  secret(key, value) {
    if (
      !['open', 'owner', 'unlock', 'identity'].includes(key) ||
      typeof value !== 'string' ||
      value.length > 4096
    )
      throw new Error('Invalid password input.');
    this.#secrets.set(key, value);
  }
  clearSecrets() {
    this.#secrets.clear();
    this.secretEpoch++;
  }
  async request(operation, extra = {}, context = this.current(), fonts = false) {
    this.guard(context);
    const result = await this.studio.pdfEditing.request(
      operation,
      {
        page: context.pageIndex,
        ...extra,
      },
      context.sourceId,
    );
    this.guard(context);
    return result;
  }
  async refresh() {
    const context = this.current(),
      epoch = ++this.epoch;
    const data = await this.request('pdf-tools', {}, context, true);
    if (epoch !== this.epoch) return;
    const sameSource =
      this.context?.sourceId === context.sourceId &&
      this.context?.documentId === context.documentId;
    const differentDocument =
      this.context &&
      (this.context.documentId !== context.documentId ||
        (this.context.sourceId !== context.sourceId && this.context.pageId !== context.pageId));
    if (differentDocument) {
      const certificateOptions = Object.fromEntries(
        Object.entries(this.draft).filter(([key]) => key.startsWith('cert') || key === 'tsaUrl'),
      );
      this.draft = { ...DEFAULT_DRAFT, ...TEXT_TOOLS_DRAFT, ...certificateOptions };
      this.clearSecrets();
    }
    if (!sameSource) {
      this.preflight = this.search = this.comparison = this.storyPreview = this.analysis = null;
      this.officePreview = this.officeReport = null;
      this.draft.officeTables = '[]';
    }
    this.context = context;
    this.data = data;
    const fieldName = this.studio.pdfEditing.draft?.fieldName;
    if (
      (!sameSource || this.draft.formField !== fieldName) &&
      data.forms?.fields.some((item) => item.field.name === fieldName)
    )
      this.selectForm(fieldName);
    if (!this.draft.xmp && data.production?.xmp) this.draft.xmp = data.production.xmp;
    this.studio.publish();
  }
  async apply(commands, label, binary = {}) {
    const result = await this.studio.pdfEditing.apply(commands, label, binary);
    await this.refresh();
    return result;
  }
  async production(command, label = 'Update document properties') {
    return this.apply([{ type: 'production', command }], label);
  }
  selectedPages() {
    return pageRange(
      this.draft.productionPages,
      this.data?.production?.page_boxes?.length || 0,
      this.studio.page?.pdfPage || 0,
    );
  }
  async runPreflight() {
    this.preflight = await this.request('pdf-preflight', { profile: this.draft.preflightProfile });
    this.studio.publish();
  }
  selectForm(name) {
    const item = this.data?.forms?.fields.find((item) => item.field.name === name);
    if (!item) return;
    Object.assign(this.draft, {
      formField: name,
      formRename: name.slice(name.lastIndexOf('.') + 1),
      formTooltip: item.tooltip || '',
      formMapping: item.mapping_name || '',
      formRequired: !!item.field.required,
      formReadOnly: !!item.field.read_only,
      formNoExport: !!item.no_export,
      formMultiline: !!item.multiline,
      formPassword: !!item.password,
      formMaxLength: item.max_length == null ? '' : String(item.max_length),
      formAlignment: item.alignment || 'left',
      formFontSize: '',
      formColor: '',
      formDefaultValue: item.default_value?.kind === 'text' ? item.default_value.value : '',
      formOptions: (item.field.options || [])
        .map((option) => `${option.export} = ${option.display}`)
        .join('\n'),
    });
    const calculation = this.data.forms.calculations.find((rule) => rule.field === name);
    this.draft.formCurrentRule = calculation ? formatCalculation(calculation.expression) : '';
    this.draft.formExpression = this.draft.formCurrentRule;
    this.draft.formInputs = '';
    this.draft.formCalculationKind = calculation ? 'expression' : 'sum';
    this.draft.formPrecision = String(calculation?.precision ?? 2);
    this.draft.formEmptyZero = calculation?.empty_as_zero ?? true;
    if (
      calculation &&
      ['sum', 'product', 'minimum', 'maximum', 'average'].includes(calculation.expression.op) &&
      calculation.expression.values.every((value) => value.op === 'field')
    ) {
      this.draft.formCalculationKind = calculation.expression.op;
      this.draft.formInputs = calculation.expression.values.map((value) => value.name).join('\n');
      this.draft.formPrecision = String(calculation.precision);
      this.draft.formEmptyZero = calculation.empty_as_zero;
    }
    this.studio.publish();
  }
  requireForm() {
    const name = this.draft.formField;
    if (
      !this.snapshot().loaded ||
      !this.data?.forms?.fields.some((item) => item.field.name === name)
    )
      throw new Error('Select a field in the current PDF.');
    return name;
  }
  async formCommand(command, label = 'Update PDF form') {
    const result = await this.apply([{ type: 'form_workflow', command }], label);
    if (command.type === 'rename_field') {
      const renamed = command.name.slice(0, command.name.lastIndexOf('.') + 1) + command.new_name;
      const item = this.data?.forms?.fields.find((item) => item.field.name === renamed);
      if (item && this.snapshot().loaded) {
        const value = item.field.value?.value;
        Object.assign(this.studio.pdfEditing.draft, {
          fieldName: item.field.name,
          fieldValue: Array.isArray(value) ? value.join('\n') : String(value ?? ''),
        });
        this.selectForm(item.field.name);
      }
    }
    return result;
  }
  async patchForm() {
    const name = this.requireForm(),
      d = this.draft;
    const info = this.data.forms.fields.find((item) => item.field.name === name).field;
    const patch = {
      required: !!d.formRequired,
      read_only: !!d.formReadOnly,
      no_export: !!d.formNoExport,
      tooltip: d.formTooltip,
      mapping_name: d.formMapping,
      clear: [],
    };
    if (info.field_type === 'Tx') {
      Object.assign(patch, {
        multiline: !!d.formMultiline,
        password: !!d.formPassword,
        alignment: d.formAlignment,
        default_value: { kind: 'text', value: d.formDefaultValue },
      });
      if (String(d.formMaxLength).trim()) {
        const length = Number(d.formMaxLength);
        if (!Number.isSafeInteger(length) || length < 1 || length > 1000000)
          throw new Error('Maximum length must be between 1 and 1,000,000.');
        patch.max_length = length;
      } else patch.clear.push('max_length');
    }
    if (info.field_type === 'Ch') patch.options = fieldOptions(d.formOptions);
    if (String(d.formFontSize).trim()) {
      const size = Number(d.formFontSize);
      if (!Number.isFinite(size) || size < 1 || size > 1000)
        throw new Error('Field font size must be from 1 to 1000 points.');
      patch.font_size = size;
    }
    if (String(d.formColor).trim()) {
      if (!/^#[0-9a-f]{6}$/i.test(d.formColor)) throw new Error('Use a color such as #204060.');
      patch.color = [1, 3, 5].map(
        (index) => parseInt(d.formColor.slice(index, index + 2), 16) / 255,
      );
    }
    return this.formCommand({ type: 'patch_field', name, patch }, 'Update form field properties');
  }
  async importXfa(file, context = this.current()) {
    this.guard(context);
    if (!file || file.size > 16 * 1024 * 1024)
      throw new Error('Choose an XFA datasets XML file smaller than 16 MB.');
    const xml = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer());
    this.guard(context);
    return this.formCommand(
      { type: 'import_xfa_datasets', xml, synchronize_acroform: !!this.draft.xfaSynchronize },
      'Import XFA datasets',
    );
  }
  async exportXfa(index) {
    const result = await this.request(
      index == null ? 'pdf-xfa-datasets' : 'pdf-xfa-packet',
      index == null ? {} : { packetIndex: index },
    );
    const name =
      index == null ? 'datasets' : this.data?.forms?.xfa.packets[index]?.name || 'packet';
    download(new Blob([result.bytes], { type: 'application/xml' }), `${safeFilename(name)}.xml`);
  }
  selectedFormNames() {
    if (!['all', 'selected'].includes(this.draft.formDataScope))
      throw new Error('Choose all fields or the selected field.');
    return this.draft.formDataScope === 'selected' ? [this.requireForm()] : [];
  }
  async exportFormData() {
    const format = this.draft.formDataFormat;
    if (!['fdf', 'xfdf'].includes(format)) throw new Error('Choose FDF or XFDF form data.');
    const result = await this.request('pdf-form-data', {
      format,
      fields: this.selectedFormNames(),
    });
    download(
      new Blob([result.bytes], {
        type: format === 'xfdf' ? 'application/vnd.adobe.xfdf' : 'application/vnd.fdf',
      }),
      `${safeFilename(this.studio.document.title)}-form-data.${format}`,
    );
  }
  async importFormData(file, context = this.current()) {
    this.guard(context);
    if (!file) throw new Error('Choose an FDF or XFDF form data file.');
    const format = /\.xfdf$/i.test(file.name) ? 'xfdf' : /\.fdf$/i.test(file.name) ? 'fdf' : null;
    if (!format || file.size > 16 * 1024 * 1024)
      throw new Error('Choose an FDF or XFDF form data file smaller than 16 MB.');
    const bytes = new Uint8Array(await file.arrayBuffer());
    this.guard(context);
    return this.apply([], 'Import form field values', {
      formDataBytes: bytes,
      formDataFormat: format,
      formDataIgnoreUnknown: !!this.draft.formDataIgnoreUnknown,
    });
  }
  officeOptions() {
    if (!['docx', 'xlsx', 'pptx'].includes(this.draft.officeFormat))
      throw new Error('Choose a supported Office format.');
    const reviewed = JSON.parse(this.draft.officeTables || '[]');
    if (!Array.isArray(reviewed) || reviewed.length > 5000)
      throw new Error('The reviewed table selection is invalid.');
    return {
      format: this.draft.officeFormat,
      pages: pageRange(
        this.draft.officePages,
        this.data?.document?.pages?.length || 0,
        this.studio.page?.pdfPage || 0,
      ),
      reviewed_tables: reviewed,
    };
  }
  async analyzeOffice() {
    this.officePreview = await this.request('pdf-office-preview', {
      conversion: this.officeOptions(),
    });
    this.studio.publish();
  }
  toggleOfficeTable(page, id) {
    const table = this.officePreview?.tables.find((item) => item.page === page && item.id === id);
    if (!table || !this.snapshot().loaded)
      throw new Error('Analyze the current PDF before choosing a table.');
    const selected = this.officeOptions().reviewed_tables;
    const exists = selected.some((item) => item.page === page && item.id === id);
    this.option(
      'officeTables',
      JSON.stringify(
        exists
          ? selected.filter((item) => item.page !== page || item.id !== id)
          : [...selected, { page, id }],
      ),
    );
  }
  async exportOffice() {
    const result = await this.request('pdf-office-export', { conversion: this.officeOptions() });
    this.officeReport = result.report;
    download(
      new Blob([result.bytes], { type: result.mimeType }),
      `${safeFilename(this.studio.document.title)}.${result.extension}`,
    );
    this.studio.publish();
  }
  async runSearch() {
    this.search = await this.request('pdf-search', {
      query: {
        text: this.draft.searchText,
        case_sensitive: this.draft.searchCase === true || this.draft.searchCase === 'true',
        whole_word: this.draft.searchWholeWord === true || this.draft.searchWholeWord === 'true',
        max_results: 1000,
      },
    });
    this.studio.publish();
  }
  async selectSearch(index) {
    const match = this.search?.matches?.[index];
    if (!match) throw new Error('Search result is no longer available.');
    await this.selectSourcePage(match.page);
    await this.studio.pdfEditing.refresh();
    this.studio.tool = 'pdf-object';
    this.studio.pdfEditing.objectEditing.select([match.target.id]);
    this.studio.publish();
  }
  async selectSourcePage(index) {
    const sourceId = this.context?.sourceId;
    const page = this.studio.document.pages.find(
      (p) => p.pdfSourceId === sourceId && p.pdfPage === index,
    );
    if (!page) throw new Error('This source page is not included in the current project.');
    this.studio.selectedId = page.id;
    this.studio.selection = new Set([page.id]);
    this.studio.selectedAnnotationId = null;
    await this.studio.renderPreview();
    this.studio.publish();
  }
  async replaceSearch(index) {
    const match = this.search?.matches?.[index];
    if (!match) throw new Error('Search result is no longer available.');
    const command = searchReplacement(match, this.draft.searchReplacement, {
      stories: this.data?.stories || [],
    });
    await this.apply([command], 'Replace matching PDF text');
    await this.runSearch();
  }
  async compareFile(file, context = this.current()) {
    if (file.size > 256 * 1024 * 1024) throw new Error('Comparison PDFs are limited to 256 MB.');
    this.comparison = await this.request(
      'pdf-compare',
      { otherBytes: new Uint8Array(await file.arrayBuffer()) },
      context,
    );
    this.comparison.name = file.name;
    this.studio.publish();
  }
  async attachFile(file, context = this.current()) {
    if (file.size > 32 * 1024 * 1024)
      throw new Error('Individual attachments are limited to 32 MB.');
    const attachmentBytes = new Uint8Array(await file.arrayBuffer());
    this.guard(context);
    await this.apply([], 'Add attachment', {
      attachmentBytes,
      attachmentOptions: {
        name: file.name,
        mime_type: file.type || 'application/octet-stream',
        relationship: 'Unspecified',
      },
    });
  }
  attachmentEntry(id, context = this.current()) {
    if (this.context?.document !== context.document || this.context?.sourceId !== context.sourceId)
      throw new Error('Inspect the current PDF again before using its attachments.');
    const entry = this.data?.production?.attachments?.find((a) => a.id === id);
    if (!entry) throw new Error('Attachment is no longer available.');
    return entry;
  }
  async attachmentCommand(command, label) {
    this.attachmentEntry(command.id);
    const result = await this.production(command, label);
    // A direct Filespec acquires an indirect ID when renamed; a removed file
    // has no usable ID. End the completed edit instead of retaining either ID.
    if (this.draft.attachmentId === command.id) {
      this.draft.attachmentId = '';
      this.draft.attachmentName = '';
      this.studio.publish();
    }
    return result;
  }
  async downloadAttachment(id) {
    const context = this.current(),
      entry = this.attachmentEntry(id, context);
    const result = await this.request('pdf-attachment', { attachmentId: id }, context);
    download(
      new Blob([result.bytes], { type: entry.mime_type || 'application/octet-stream' }),
      entry.name.replace(/[\\/]/g, '_'),
    );
  }
  async outputProfile(file, context = this.current()) {
    if (file.size > 16 * 1024 * 1024) throw new Error('ICC profiles are limited to 16 MB.');
    const outputProfileBytes = new Uint8Array(await file.arrayBuffer());
    this.guard(context);
    await this.apply([], 'Embed output intent', {
      outputProfileBytes,
      outputProfileName: file.name,
    });
  }
  async setBoxes() {
    const inset = Number(this.draft.boxInset);
    if (!Number.isFinite(inset) || inset < 0)
      throw new Error('Enter a non-negative inset in PDF points.');
    const kind = this.draft.boxKind;
    if (!['crop', 'trim', 'bleed', 'art'].includes(kind)) throw new Error('Choose a page box.');
    const commands = this.selectedPages().map((page) => {
      const media = this.data.production.page_boxes.find((p) => p.page === page)?.media;
      if (!media) throw new Error('Refresh page information before setting boxes.');
      const rect = [media[0] + inset, media[1] + inset, media[2] - inset, media[3] - inset];
      if (rect[2] <= rect[0] || rect[3] <= rect[1])
        throw new Error('The inset leaves no printable page area.');
      return {
        type: 'production',
        command: {
          type: 'set_page_boxes',
          pages: [page],
          crop: null,
          trim: null,
          bleed: null,
          art: null,
          [kind]: rect,
        },
      };
    });
    await this.apply(commands, 'Set page boxes');
  }
  async setLabels() {
    const pages = this.selectedPages(),
      start = Number(this.draft.labelStart);
    if (!Number.isSafeInteger(start) || start < 1 || start > 0xffffffff)
      throw new Error('Enter a positive page label number.');
    const ranges = [...(this.data.production.page_labels || [])].filter((r) => r.page !== pages[0]);
    ranges.push({
      page: pages[0],
      style: this.draft.labelStyle,
      prefix: this.draft.labelPrefix,
      start,
    });
    await this.production({ type: 'set_page_labels', ranges }, 'Set page numbering');
  }
  async sanitize() {
    const d = this.draft;
    await this.production(
      {
        type: 'sanitize',
        options: {
          javascript: !!d.sanitizeJavascript,
          external_actions: !!d.sanitizeExternal,
          attachments: !!d.sanitizeAttachments,
          metadata: !!d.sanitizeMetadata,
          comments: !!d.sanitizeComments,
          thumbnails: !!d.sanitizeThumbnails,
          private_data: !!d.sanitizePrivate,
        },
      },
      'Remove selected document data',
    );
  }
  story(explicit) {
    return (
      explicit ||
      buildTextStory(this.draft, {
        pageCount: this.data?.production?.page_boxes?.length || 0,
        pageIndex: this.studio.page?.pdfPage || 0,
        stories: this.data?.stories || [],
        analysis: this.analysis,
      })
    );
  }
  async previewStory(explicit) {
    this.storyPreview = await this.request(
      'pdf-story-layout',
      { story: this.story(explicit) },
      this.current(),
      true,
    );
    this.studio.publish();
  }
  async applyStory(explicit) {
    const story = this.story(explicit);
    const previous = this.data?.stories?.find((entry) => entry.story?.id === story.id)?.story;
    const affectedPages = [
      ...new Set(
        [...(previous?.frames || []), ...story.frames].flatMap((frame) => [
          frame.page,
          frame.target_page ?? frame.page,
        ]),
      ),
    ];
    const result = await this.apply(
      [{ type: 'apply_text_story', story }],
      'Reflow linked text story',
      { affectedPages },
    );
    const stored = this.data?.stories?.find((entry) => entry.story?.id === story.id);
    if (stored) this.draft = storyDraft(stored, this.draft);
    this.studio.publish();
    return result;
  }
  selectStory(id) {
    const story = this.data?.stories?.find((entry) => entry.story?.id === id || entry.id === id);
    if (!story) throw new Error('Text story is no longer available.');
    this.draft = storyDraft(story, this.draft);
    this.studio.publish();
  }
  async analyzeText() {
    this.analysis = await this.request('pdf-analysis');
    this.studio.publish();
  }
  async selectCandidate(id, kind) {
    const analysis = this.analysis;
    const candidates =
      kind === 'table'
        ? analysis?.tables
        : kind === 'reading_order'
          ? analysis?.reading_orders
          : analysis?.paragraphs;
    const candidate = candidates?.find((item) => item.id === id);
    if (!candidate)
      throw new Error(
        'The layout candidate is no longer available. Analyze the current page again.',
      );
    const targets = candidate.targets || candidate.cells.flatMap((cell) => cell.targets);
    await this.selectSourcePage(analysis.page);
    await this.studio.pdfEditing.refresh();
    const objects = new Map(this.studio.pdfEditing.objectEditing.items.map((o) => [o.id, o]));
    if (targets.some((target) => objects.get(target.id)?.fingerprint !== target.fingerprint))
      throw new Error('The layout candidate has changed. Analyze the current revision again.');
    this.studio.tool = 'pdf-object';
    this.studio.pdfEditing.objectEditing.select(targets.map((target) => target.id));
    this.studio.publish();
  }
  async exportProtected() {
    const context = this.studio.document,
      d = this.draft,
      userPassword = this.#secrets.get('open') || '',
      ownerPassword = this.#secrets.get('owner') || '',
      protection = {
        print: !!d.print,
        high_quality_print: !!d.highQualityPrint,
        copy: !!d.copy,
        modify: !!d.modify,
        annotate: !!d.annotate,
        fill_forms: !!d.fillForms,
        assemble: !!d.assemble,
        encrypt_metadata: !!d.encryptMetadata,
      };
    try {
      const { blob, name } = await this.studio.createPdf();
      if (this.studio.document !== context)
        throw new Error('The project changed before protection was applied.');
      const result = await this.studio.processor.request('pdf-protect', {
        bytes: new Uint8Array(await blob.arrayBuffer()),
        userPassword,
        ownerPassword,
        protection,
      });
      if (this.studio.document !== context)
        throw new Error('The project changed while preparing protected output.');
      download(
        new Blob([result.bytes], { type: 'application/pdf' }),
        name.replace(/\.pdf$/i, '-protected.pdf'),
      );
      this.studio.status = 'Saved PDF with AES-256 password protection';
    } finally {
      this.clearSecrets();
      this.studio.publish();
    }
  }
  ensureUnlockCapacity(count) {
    if (!Number.isInteger(count) || count < 0 || this.pendingUnlock.length + count > 8)
      throw new Error('Unlock the pending PDFs before adding more password-protected files.');
  }
  queueLocked(file, context) {
    return this.queueLockedBatch([file], context);
  }
  queueLockedBatch(files, { batchId = crypto.randomUUID(), newProject = false, title } = {}) {
    if (
      !Array.isArray(files) ||
      files.some((file) => !(file instanceof Blob) || typeof file.name !== 'string')
    )
      throw new Error('Choose valid password-protected PDF files.');
    this.ensureUnlockCapacity(files.length);
    if (!files.length) return;
    // Existing projects may use the archive format's 250-character titles.
    // Append operations do not rename them or need a new-project title.
    if (!newProject) title = undefined;
    if (
      typeof batchId !== 'string' ||
      !batchId ||
      batchId.length > 200 ||
      /[\u0000-\u001f\u007f]/.test(batchId) ||
      typeof newProject !== 'boolean' ||
      (title !== undefined &&
        (typeof title !== 'string' ||
          !title.trim() ||
          title.length > 200 ||
          /[\u0000-\u001f\u007f]/.test(title)))
    )
      throw new Error('Invalid protected-PDF import context.');
    const batch = {
      id: batchId,
      documentId: this.studio.document.id,
      remaining: files.length,
      total: files.length,
      settled: false,
      cancelRequested: false,
    };
    const completion = new Promise((resolve, reject) => {
      batch.resolve = resolve;
      batch.reject = reject;
    });
    // Ordinary manual imports need not observe completion. Workflow observers
    // can still await the original promise and receive cancellation normally.
    void completion.catch(() => {});
    this.pendingUnlock.push(
      ...files.map((file) => ({
        file,
        documentId: batch.documentId,
        newProject,
        title,
        batch,
      })),
    );
    this.unlockEpoch++;
    this.studio.status = `Enter the password for ${this.pendingUnlock[0].file.name} in Protect & certificates`;
    this.studio.publish();
    return Object.freeze({
      kind: 'deferred-document-import',
      completion,
      cancel: () => this.cancelUnlockBatch(batch),
    });
  }
  cancelUnlockBatch(batch) {
    if (batch.settled) return;
    const current = this.pendingUnlock[0]?.batch === batch;
    this.pendingUnlock = this.pendingUnlock.filter((item) => item.batch !== batch);
    batch.cancelRequested = true;
    this.settleUnlockCancellation(batch);
    if (current) this.clearSecrets();
    this.unlockEpoch++;
    this.studio.publish();
  }
  settleUnlockCancellation(batch) {
    if (batch.settled || (this.unlocking?.batch === batch && this.unlocking.committing)) return;
    batch.settled = true;
    batch.reject(new DOMException('Protected PDF import cancelled.', 'AbortError'));
  }
  cancelUnlock() {
    const batch = this.pendingUnlock[0]?.batch;
    if (batch) this.cancelUnlockBatch(batch);
    else {
      this.clearSecrets();
      this.studio.publish();
    }
  }
  clearPendingUnlocks() {
    const batches = new Set(this.pendingUnlock.map((item) => item.batch));
    if (this.unlocking) batches.add(this.unlocking.batch);
    this.pendingUnlock = [];
    for (const batch of batches) {
      if (batch.settled) continue;
      batch.cancelRequested = true;
      this.settleUnlockCancellation(batch);
    }
    this.unlockEpoch++;
    this.clearSecrets();
    this.studio.publish();
  }
  async unlock() {
    const pending = this.pendingUnlock[0];
    if (!pending) throw new Error('Choose a password-protected PDF first.');
    if (this.unlocking) throw new Error('Wait for the current PDF to finish unlocking.');
    this.unlocking = pending;
    const target = this.studio.document;
    const guard = () => {
      if (this.pendingUnlock[0] !== pending || pending.batch.settled)
        throw new DOMException('Protected PDF import cancelled.', 'AbortError');
      if (pending.documentId !== this.studio.document.id || this.studio.document !== target)
        throw new Error(
          'The target project changed while unlocking. Cancel this import and open the PDF again.',
        );
    };
    try {
      guard();
      const password = this.#secrets.get('unlock') || '';
      const bytes = new Uint8Array(await pending.file.arrayBuffer());
      guard();
      const result = await this.studio.processor.request('pdf-unlock', {
        bytes,
        options: { password, allow_decrypted_output: true },
      });
      guard();
      // Cancellation can stop queued files, but an import already handed to
      // the controller may be persisting or activating its document. Keep the
      // batch receipt pending until that operation's real outcome is visible.
      pending.committing = true;
      const imported = await this.studio.importFiles(
        [new File([result.bytes], pending.file.name, { type: 'application/pdf' })],
        {
          newProject: pending.newProject,
          ...(pending.title === undefined ? {} : { title: pending.title }),
        },
      );
      if (imported?.kind === 'deferred-document-import') {
        imported.cancel();
        throw new Error('The PDF still requires a password. Try unlocking the original again.');
      }
      // Import owns persistence/activation. Keep the item and its New/Open
      // intent until that operation succeeds, so a failed save can be retried.
      const index = this.pendingUnlock.indexOf(pending);
      if (index >= 0) this.pendingUnlock.splice(index, 1);
      const batch = pending.batch;
      if (pending.newProject) {
        for (const item of this.pendingUnlock) {
          if (item.batch !== batch || item.documentId !== target.id) continue;
          item.documentId = this.studio.document.id;
          item.newProject = false;
        }
      }
      batch.documentId = this.studio.document.id;
      if (!batch.settled && --batch.remaining === 0) {
        batch.settled = true;
        batch.resolve({ documentId: batch.documentId, importedFiles: batch.total });
      }
      this.studio.status =
        'Opened an editable, unencrypted copy. Use Protect to create a password-protected output.';
      if (this.pendingUnlock.length) this.unlockEpoch++;
    } finally {
      pending.committing = false;
      this.unlocking = null;
      if (pending.batch.cancelRequested) this.settleUnlockCancellation(pending.batch);
      this.clearSecrets();
      this.studio.publish();
    }
  }
  async importIdentity() {
    const file = this.pendingIdentity;
    if (!file) throw new Error('Choose a signing identity file.');
    try {
      const bytes = new Uint8Array(await file.arrayBuffer());
      if (/\.(p12|pfx)$/i.test(file.name))
        await this.certificates.importIdentity({
          format: 'pkcs12',
          bytes,
          password: this.#secrets.get('identity') || '',
        });
      else
        await this.certificates.importIdentity({
          format: 'pem',
          certificateBytes: bytes,
          privateKeyBytes: bytes,
          password: this.#secrets.get('identity') || '',
        });
      this.pendingIdentity = null;
    } finally {
      this.clearSecrets();
      this.studio.publish();
    }
  }
  validationOptions() {
    return {
      verification_time_unix: Math.floor(Date.now() / 1000),
      trusted_roots_der: this.trustedRoots,
    };
  }
  async sign() {
    const document = this.studio.document,
      { blob, name } = await this.studio.createPdf();
    const result = await this.certificates.sign(new Uint8Array(await blob.arrayBuffer()), {
      name: this.draft.certName,
      reason: this.draft.certReason,
      location: this.draft.certLocation,
      tsaUrl: this.draft.tsaUrl,
      validationOptions: this.validationOptions(),
    });
    if (this.studio.document !== document)
      throw new Error('The project changed while signing. Sign the current revision again.');
    const bytes = result.bytes || result;
    download(
      bytes instanceof Blob ? bytes : new Blob([bytes], { type: 'application/pdf' }),
      name.replace(/\.pdf$/i, '-signed.pdf'),
    );
    this.studio.status = 'Saved certificate-signed PDF';
    this.studio.publish();
  }
  async verify() {
    const context = this.current();
    const bytes = new Uint8Array(
      await (await this.studio.assets.get(context.sourceId)).arrayBuffer(),
    );
    this.guard(context);
    await this.certificates.verify(bytes, this.validationOptions());
    this.guard(context);
    this.studio.publish();
  }
  async importTrust(files) {
    for (const file of files) {
      if (file.size > 4 * 1024 * 1024) throw new Error('Certificate bundles are limited to 4 MB.');
      await this.certificates.importTrust(new Uint8Array(await file.arrayBuffer()));
    }
    this.studio.publish();
  }
  async importEvidence(files) {
    for (const file of files) {
      if (file.size > 16 * 1024 * 1024)
        throw new Error('Validation evidence files are limited to 16 MB.');
      const kind = /\.crl$/i.test(file.name)
        ? 'crl'
        : /\.ocsp$/i.test(file.name)
          ? 'ocsp'
          : 'certificate';
      await this.certificates.importEvidence({
        kind,
        bytes: new Uint8Array(await file.arrayBuffer()),
      });
    }
    this.studio.publish();
  }
  async exportEvidence(timestamp = false) {
    const context = this.current();
    const bytes = new Uint8Array(
      await (await this.studio.assets.get(context.sourceId)).arrayBuffer(),
    );
    this.guard(context);
    const result = timestamp
      ? await this.certificates.timestampDocument(bytes, {
          tsaUrl: this.draft.tsaUrl,
          validationOptions: this.validationOptions(),
        })
      : await this.certificates.embedEvidence(bytes, this.validationOptions());
    this.guard(context);
    download(
      new Blob([result.bytes || result], { type: 'application/pdf' }),
      `${safeFilename(this.studio.document.title)}-${timestamp ? 'timestamped' : 'validation'}.pdf`,
    );
  }
  async dispose() {
    this.clearPendingUnlocks();
    this.pendingIdentity = null;
    await this.certificates.clear();
  }
}

export function dispatchDocumentTools(studio, command, pickers) {
  const w = studio.documentTools,
    { type, key, value } = command;
  const run = (label, fn) => studio.run(label, fn);
  if (type === 'doc-option' || type === 'cert-option') return w.option(key, value);
  if (type === 'doc-secret' || type === 'cert-secret') return w.secret(key, value);
  const pick = (picker, requestKey) => {
    studio[requestKey] = w.current();
    pickers[picker].click();
  };
  switch (type) {
    case 'doc-tools-inspect':
      return run('Inspecting document tools…', () => w.refresh());
    case 'doc-layer':
      return run('Updating PDF layers…', () =>
        w.apply([{ type: 'layers', command: command.command }], 'Update PDF layers'),
      );
    case 'doc-layer-assign-selection':
      return run('Assigning selected objects to layer…', () => {
        const selected = studio.pdfEditing.objectEditing.requireSelection('transform');
        return w.apply(
          [
            {
              type: 'edit_objects',
              page: studio.page.pdfPage,
              targets: selected.map(({ id, fingerprint }) => ({ id, fingerprint })),
              edit: { type: 'assign_layer', id: command.id },
            },
          ],
          'Add selected objects to layer',
        );
      });
    case 'doc-accessibility':
      return run('Updating document structure…', () =>
        w.apply([{ type: 'accessibility', command: command.command }], 'Update document structure'),
      );
    case 'doc-production':
      return run('Updating document properties…', () => w.production(command.command));
    case 'doc-preflight':
      return run('Checking PDF…', () => w.runPreflight());
    case 'doc-form-select':
      return w.selectForm(command.name);
    case 'doc-form-properties':
      return run('Updating field properties…', () => w.patchForm());
    case 'doc-form-rename':
      return run('Renaming form field…', () =>
        w.formCommand(
          { type: 'rename_field', name: w.requireForm(), new_name: w.draft.formRename },
          'Rename form field',
        ),
      );
    case 'doc-form-delete':
      return run('Deleting form field…', () =>
        w.formCommand({ type: 'delete_field', name: w.requireForm() }, 'Delete form field'),
      );
    case 'doc-form-calculation':
      return run('Updating calculation…', () =>
        w.formCommand(
          { type: 'set_calculation', calculation: calculationFromDraft(w.draft, w.requireForm()) },
          'Set form calculation',
        ),
      );
    case 'doc-form-calculation-remove':
      return run('Removing calculation…', () =>
        w.formCommand(
          { type: 'remove_calculation', field: w.requireForm() },
          'Remove form calculation',
        ),
      );
    case 'doc-form-recalculate':
      return run('Recalculating form…', () =>
        w.formCommand({ type: 'recalculate' }, 'Recalculate form'),
      );
    case 'doc-form-clear-values':
      return run('Clearing field values…', () =>
        w.formCommand(
          { type: 'clear_field_values', name: w.requireForm() },
          'Clear stored field values',
        ),
      );
    case 'doc-form-reset':
      return run('Resetting form values…', () =>
        w.formCommand(
          { type: 'reset_values', fields: w.selectedFormNames() },
          'Reset form values to defaults',
        ),
      );
    case 'doc-form-data-export':
      return run('Preparing form data…', () => w.exportFormData());
    case 'doc-form-data-import':
      return pick('formData', 'formDataRequest');
    case 'doc-xfa-import':
      return pick('xfaDatasets', 'xfaDatasetsRequest');
    case 'doc-xfa-export':
      return run('Preparing XFA data…', () => w.exportXfa(command.index));
    case 'doc-xfa-convert':
      return run('Converting native form fallback…', () =>
        w.formCommand({ type: 'convert_xfa', mode: command.mode }, 'Convert XFA fallback'),
      );
    case 'doc-office-preview':
      return run('Analyzing Office export…', () => w.analyzeOffice());
    case 'doc-office-export':
      return run('Creating Office document…', () => w.exportOffice());
    case 'doc-office-table-toggle':
      return w.toggleOfficeTable(command.page, command.id);
    case 'doc-office-report':
      download(
        new Blob([JSON.stringify(w.officeReport, null, 2)], { type: 'application/json' }),
        `${safeFilename(studio.document.title)}-conversion.json`,
      );
      return;
    case 'doc-preflight-export':
      download(
        new Blob([JSON.stringify(w.preflight, null, 2)], { type: 'application/json' }),
        `${safeFilename(studio.document.title)}-preflight.json`,
      );
      return;
    case 'doc-attachment-add':
      return pick('attachment', 'attachmentRequest');
    case 'doc-attachment-download':
      return run('Preparing attachment…', () => w.downloadAttachment(command.id));
    case 'doc-attachment-remove':
      return run('Removing attachment…', () =>
        w.attachmentCommand({ type: 'remove_attachment', id: command.id }, 'Remove attachment'),
      );
    case 'doc-attachment-rename':
      return run('Renaming attachment…', () =>
        w.attachmentCommand(
          {
            type: 'rename_attachment',
            id: command.id,
            name: command.name,
            description: command.description ?? null,
          },
          'Rename attachment',
        ),
      );
    case 'doc-output-profile':
      return pick('outputProfile', 'outputProfileRequest');
    case 'doc-page-boxes':
      return run('Updating page boxes…', () => w.setBoxes());
    case 'doc-page-labels':
      return run('Updating page labels…', () => w.setLabels());
    case 'doc-xmp-apply':
      return run('Updating XMP metadata…', () =>
        w.production({ type: 'set_xmp', xml: w.draft.xmp }, 'Update XMP metadata'),
      );
    case 'doc-sanitize':
      return run('Removing selected data…', () => w.sanitize());
    case 'doc-optimize':
      return run('Optimizing PDF streams…', () =>
        w.production(
          { type: 'optimize', compress_streams: true, remove_unused: true },
          'Optimize PDF without resampling',
        ),
      );
    case 'doc-viewer-preferences':
      return run('Updating print preferences…', () =>
        w.production({
          type: 'set_viewer_preferences',
          display_title: !!w.draft.displayTitle,
          reading_direction: w.draft.readingDirection,
          print_scaling: !!w.draft.printScaling,
          duplex: w.draft.duplex,
        }),
      );
    case 'doc-search':
      return run('Finding text…', () => w.runSearch());
    case 'doc-search-select':
      return run('Showing text match…', () => w.selectSearch(command.index));
    case 'doc-search-replace':
      return run('Replacing text…', () => w.replaceSearch(command.index));
    case 'doc-compare-open':
      return pick('comparePdf', 'comparePdfRequest');
    case 'doc-compare-select':
      return run('Showing changed page…', () => w.selectSourcePage(command.page));
    case 'doc-compare-export':
      download(
        new Blob([JSON.stringify(w.comparison, null, 2)], { type: 'application/json' }),
        `${safeFilename(studio.document.title)}-comparison.json`,
      );
      return;
    case 'doc-story-preview':
      return run('Laying out text story…', () => w.previewStory(command.story));
    case 'doc-story-new':
      for (const [key, value] of Object.entries(TEXT_TOOLS_DRAFT))
        if (key.startsWith('story')) w.draft[key] = value;
      w.draft.storyNeedsRepair = false;
      w.storyPreview = null;
      studio.publish();
      return;
    case 'doc-story-apply':
      return run('Reflowing text story…', () => w.applyStory(command.story));
    case 'doc-story-select':
      return w.selectStory(command.id);
    case 'doc-text-analysis':
      return run('Analyzing text layout…', () => w.analyzeText());
    case 'doc-text-candidate-select':
      return run('Showing text layout candidate…', () =>
        w.selectCandidate(command.id, command.kind),
      );
    case 'doc-protect':
      return run('Encrypting PDF…', () => w.exportProtected());
    case 'doc-unsigned-copy':
      return run('Creating unsigned working copy…', () =>
        w.apply(
          [{ type: 'production', command: { type: 'remove_signatures' } }],
          'Create unsigned working copy',
          { options: { allow_invalidate_signatures: true } },
        ),
      );
    case 'doc-unlock':
      return run('Unlocking PDF copy…', () => w.unlock());
    case 'doc-unlock-cancel':
      return w.cancelUnlock();
    case 'cert-import':
      pickers.certificate.click();
      return;
    case 'cert-trust-import':
      pickers.trustCertificate.click();
      return;
    case 'cert-trust-remove':
      w.certificates.removeTrust(command.fingerprint);
      studio.publish();
      return;
    case 'cert-evidence-import':
      pickers.signingEvidence.click();
      return;
    case 'cert-evidence-clear':
      w.certificates.clearEvidence();
      studio.publish();
      return;
    case 'cert-ocsp-fetch':
      return run('Checking certificate revocation…', () =>
        w.certificates.acquireOcsp(w.draft.ocspUrl, w.validationOptions()),
      );
    case 'cert-embed-evidence':
      return run('Embedding validation evidence…', () => w.exportEvidence());
    case 'cert-document-timestamp':
      return run('Timestamping PDF…', () => w.exportEvidence(true));
    case 'cert-report-export':
      download(
        new Blob([JSON.stringify(w.certificates.verificationReport(), null, 2)], {
          type: 'application/json',
        }),
        `${safeFilename(studio.document.title)}-signatures.json`,
      );
      return;
    case 'cert-import-apply':
      return run('Loading signing identity…', () => w.importIdentity());
    case 'cert-clear':
      w.pendingIdentity = null;
      w.clearSecrets();
      return run('Clearing signing identity…', () => w.certificates.clear());
    case 'cert-sign':
      return run('Signing PDF…', () => w.sign());
    case 'cert-verify':
      return run('Verifying signatures…', () => w.verify());
    default:
      throw new Error(`Unknown document tool: ${type}`);
  }
}
