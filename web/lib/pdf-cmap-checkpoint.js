// Native edits retain the session's registered CMaps. These operations use
// existing resource dictionaries or generate self-contained font encodings.
// Unknown future commands deliberately require another discovery pass.
const ordinary = new Set([
  'set_rotation',
  'set_crop_box',
  'reset_crop_box',
  'select_pages',
  'reorder_pages',
  'delete_pages',
  'insert_blank_page',
  'set_metadata',
  'add_annotation',
  'update_annotation',
  'replace_annotation',
  'delete_annotation',
  'set_field_value',
  'add_field',
  'set_bookmarks',
  'add_bookmark',
  'add_text',
  'replace_text_run',
  'add_text_frame',
  'apply_text_story',
  'set_image_transform',
  'delete_image',
]);
const nested = {
  edit_objects: [
    'edit',
    new Set([
      'assign_layer',
      'replace_text_frame',
      'group',
      'ungroup',
      'replace_path',
      'transform',
      'transform_each',
      'delete',
      'duplicate',
      'arrange',
      'style',
      'replace_text',
      'clip',
      'copy_to_page',
    ]),
  ],
  form_workflow: [
    'command',
    new Set([
      'patch_field',
      'rename_field',
      'delete_field',
      'add_signature_field',
      'add_radio_group',
      'set_calculation',
      'remove_calculation',
      'recalculate',
      'import_values',
      'reset_values',
      'clear_field_values',
      'import_xfa_datasets',
      'convert_xfa',
    ]),
  ],
  production: [
    'command',
    new Set([
      'set_page_boxes',
      'set_page_labels',
      'sanitize',
      'set_xmp',
      'remove_attachment',
      'rename_attachment',
      'remove_signatures',
      'set_viewer_preferences',
      'optimize',
    ]),
  ],
  accessibility: [
    'command',
    new Set([
      'set_language',
      'patch_node',
      'create_node',
      'move_node',
      'reorder_children',
      'delete_node',
      'auto_tag',
      'rebuild_parent_tree',
    ]),
  ],
  layers: [
    'command',
    new Set([
      'create',
      'rename',
      'set_visibility',
      'set_locked',
      'set_usage',
      'set_order',
      'save_configuration',
      'activate_configuration',
      'delete_configuration',
      'delete_unused',
      'assign_pages',
    ]),
  ],
};
const payloadFields = new Set([
  'id',
  'operation',
  'sourceKey',
  'resultSourceKey',
  'bytes',
  'options',
  'page',
  'font',
  'fonts',
  'fontConfigurationKey',
  'fontConfigurationOnly',
  'commands',
  'checkpointFormat',
  'imageBytes',
  'imageFormat',
  'imageWidth',
  'imageHeight',
  'imageTarget',
  'imageResource',
  'imageRect',
  'imageTransform',
  'affectedPages',
  'attachmentBytes',
  'attachmentOptions',
  'formDataBytes',
  'formDataFormat',
  'formDataIgnoreUnknown',
  'outputProfileBytes',
  'outputProfileName',
]);

export function preservesPreparedCMaps(data) {
  // Clipboard imports can introduce foreign named CMaps. Inline-image
  // promotion is also excluded: an extension dictionary formerly opaque in a
  // content stream becomes a parsed object. Future foreign-resource paths must
  // invalidate preparation too, even when they are not command-array entries.
  if (data.clipboardBytes != null) return false;
  if (Object.keys(data).some((field) => !payloadFields.has(field))) return false;
  const commands = data.commands ?? [];
  if (!Array.isArray(commands)) return false;
  return commands.every((command) => {
    if (!command || typeof command !== 'object') return false;
    if (ordinary.has(command.type)) return true;
    if (!Object.hasOwn(nested, command.type)) return false;
    const [field, operations] = nested[command.type];
    return operations.has(command[field]?.type);
  });
}
