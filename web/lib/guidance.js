/** Completion receipts for native guides. Ordinary commands take the existing
 * path; only a command carrying an opaque native ticket is observed. No editor
 * snapshots, source bytes, credentials, or command arguments are retained. */
export function createGuidanceBridge(studio, runtime, pickers = {}, { observer = null } = {}) {
  const pending = new Map();
  let enabled = false;
  let expectedCommand = '';
  const pickerFor = {
    import: 'files',
    'project-import': 'files',
    'open-project': 'project',
    'comments-import': 'comments',
    'pdf-add-image': 'pdfImage',
    'pdf-replace-image': 'pdfImage',
    'pdf-object-font': 'pdfFont',
    'doc-attachment-add': 'attachment',
    'doc-output-profile': 'outputProfile',
    'doc-compare-open': 'comparePdf',
    'doc-xfa-import': 'xfaDatasets',
    'doc-form-data-import': 'formData',
    'cert-import': 'certificate',
    'cert-trust-import': 'trustCertificate',
    'cert-evidence-import': 'signingEvidence',
  };
  const busyMessage = 'Wait for the current operation to finish, then try again.';
  const isBusy = () => studio.busy || studio.storage?.busy || studio.projectLibrary?.busy;
  function release(input, operation) {
    // A reentrant dispatcher can replace a picker before an earlier invocation
    // returns or rejects. Only the current owner may remove its pending ticket.
    if (pending.get(input) === operation) pending.delete(input);
  }
  function failed(operation, error) {
    if (error?.name === 'AbortError' || error?.kind === 'cancelled') operation.cancelled = true;
    else operation.error = error?.message || String(error);
  }
  function reply(operation, status, message = '') {
    if (operation.done) return;
    operation.done = true;
    if (operation.token)
      runtime.studioGuidanceReceipt?.(JSON.stringify({ token: operation.token, status, message }));
    if (operation.workflow)
      return observer
        .finishCommand(operation.workflow, status, message)
        .catch((error) => observer.failed(error));
  }
  function outcome(operation) {
    if (operation.cancelled) return reply(operation, 'cancelled');
    const error = operation.error;
    return reply(operation, error ? 'failed' : 'succeeded', error || '');
  }
  function invoke(operation, action) {
    // run() captures this object before its first await. Reentrant commands and
    // unrelated background work never inherit it after dispatch has returned.
    const previous = studio.guidanceOperation;
    studio.guidanceOperation = operation;
    try {
      return action();
    } finally {
      studio.guidanceOperation = previous;
    }
  }
  async function complete(operation, action) {
    try {
      // The chooser opens synchronously; its file operation waits for the
      // durable workflow ticket before it can modify the document.
      if (operation.workflow) await operation.workflow.ready;
      if (operation.workflow) observer.validateCommand(operation.workflow);
      const result = await invoke(operation, action);
      if (result?.kind === 'deferred-document-import') {
        if (typeof result.completion?.then !== 'function' || typeof result.cancel !== 'function')
          throw new Error('The pending document import has no completion receipt.');
        // The import's run() has finished and released the document busy flag.
        // Keep only its original receipt pending while the user supplies a
        // password or cancels that specific batch in the normal tools.
        await (operation.workflow && observer.deferCommand
          ? observer.deferCommand(operation.workflow, result)
          : result.completion);
        // Unlock settles the batch before its own run() finally clears busy.
        // Let that cleanup finish before a receipt schedules successor work.
        await Promise.resolve();
      }
      await outcome(operation);
      return result;
    } catch (error) {
      failed(operation, error);
      await outcome(operation);
      // The command boundary owns user-facing error presentation.
      throw error;
    }
  }
  return {
    wrap(dispatch) {
      return function guidedDispatch(input) {
        let command = input;
        if (typeof input === 'string') {
          try {
            command = JSON.parse(input);
          } catch {
            return dispatch(input);
          }
        }
        if (command?.type === 'guidance-state') {
          enabled = command.enabled === true;
          expectedCommand = typeof command.commandType === 'string' ? command.commandType : '';
          return;
        }
        // Native controls already carry a ticket. Host keyboard shortcuts use
        // the same native matching rules only while a guide is active. The
        // ordinary inactive path does not serialize or cross the WASM boundary.
        if (
          enabled &&
          !command?.guidance &&
          (!expectedCommand || command?.type === expectedCommand)
        ) {
          const ticket = runtime.studioGuidanceTicket?.(JSON.stringify(command));
          if (typeof ticket === 'string' && ticket) command = { ...command, guidance: ticket };
        }
        const pickerControl = pickers[pickerFor[command?.type]];
        let workflow = null;
        if (observer) {
          try {
            workflow = observer.beginCommand(command);
          } catch (error) {
            observer.failed(error);
            return;
          }
        }
        if ((!command?.guidance || typeof command.guidance !== 'string') && !workflow) {
          // A normal command may reuse a chooser that was opened by a guide.
          // Its eventual selection belongs to the new command, never the guide.
          const previous = pickerControl && pending.get(pickerControl);
          if (previous) {
            pending.delete(pickerControl);
            reply(previous, 'cancelled');
          }
          return dispatch(command);
        }
        const operation = { token: command.guidance, workflow, done: false };
        // A busy gate is a rejected attempt, not successful completion.
        if (isBusy()) {
          reply(operation, 'failed', busyMessage);
          return;
        }
        if (pickerControl) {
          const previous = pending.get(pickerControl);
          if (previous) reply(previous, 'cancelled');
          pending.set(pickerControl, operation);
          const finishOpening = (result) => {
            if (operation.cancelled || operation.error) {
              release(pickerControl, operation);
              outcome(operation);
            }
            // Opening a chooser is never a successful operation receipt.
            return result;
          };
          const failOpening = (error) => {
            release(pickerControl, operation);
            failed(operation, error);
            outcome(operation);
            throw error;
          };
          try {
            const result = invoke(operation, () => dispatch(command));
            return result && typeof result.then === 'function'
              ? Promise.resolve(result).then(finishOpening, failOpening)
              : finishOpening(result);
          } catch (error) {
            return failOpening(error);
          }
        }
        const completion = complete(operation, () => dispatch(command));
        // Native command callbacks discard returned promises. Register a
        // rejection handler while returning the original promise so embedding
        // callers still observe failures and cancellation when they await it.
        completion.catch(() => {});
        return completion;
      };
    },
    listen(input, handler) {
      let selectionGeneration = 0;
      input.addEventListener('change', () => {
        const generation = ++selectionGeneration;
        const operation = pending.get(input);
        pending.delete(input);
        if (!operation) return handler();
        if (!input.files?.length) {
          reply(operation, 'cancelled');
          return handler();
        }
        // A modeless chooser may return after another operation has started.
        // Reject before invoking its handler so a busy/no-op run cannot become
        // a success receipt. Clearing the value also allows reselecting a file.
        if (isBusy()) {
          input.value = '';
          reply(operation, 'failed', busyMessage);
          return;
        }
        // Native run() already presents errors. Avoid an unhandled rejection
        // from the DOM listener while still returning the failure receipt.
        void complete(operation, handler).catch(() => {
          // Readiness and scope checks can reject before the handler gets to
          // consume/reset the input. Clear that selection so choosing the same
          // file again produces change rather than cancel. A later selection
          // owns the input even if this earlier operation finishes afterward.
          if (selectionGeneration === generation) input.value = '';
        });
      });
      input.addEventListener('cancel', () => {
        const operation = pending.get(input);
        pending.delete(input);
        if (operation) reply(operation, 'cancelled');
      });
    },
  };
}
