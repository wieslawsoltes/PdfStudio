/** Bounded form expressions compile to data, never JavaScript. Field names may
 * be simple identifiers or [names with spaces]. The Rust engine validates the
 * same expression tree and dependency graph before committing any PDF edit. */
export function compileCalculation(source) {
  source = String(source);
  if (!source.trim() || source.length > 16384)
    throw new Error('Enter a calculation of up to 16,384 characters.');
  const tokens = [];
  let position = 0;
  while (position < source.length) {
    if (/\s/u.test(source[position])) {
      position++;
      continue;
    }
    const tail = source.slice(position);
    let match;
    if ('+-*/(),'.includes(source[position])) {
      tokens.push({ type: source[position++] });
    } else if (source[position] === '[') {
      let end = position + 1,
        name = '';
      for (; end < source.length; end++) {
        if (source[end] === ']') {
          if (source[end + 1] === ']') {
            name += ']';
            end++;
            continue;
          }
          break;
        }
        name += source[end];
      }
      if (end >= source.length) throw new Error('Close the field name with ].');
      if (!name.trim() || name.length > 1024 || /[\u0000-\u001f\u007f]/.test(name))
        throw new Error('Use a nonempty field name without control characters.');
      tokens.push({ type: 'field', value: name });
      position = end + 1;
    } else if ((match = /^(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?/.exec(tail))) {
      const value = Number(match[0]);
      if (!Number.isFinite(value)) throw new Error('Calculation numbers must be finite.');
      tokens.push({ type: 'number', value });
      position += match[0].length;
    } else if ((match = /^[\p{L}_][\p{L}\p{N}_.]*/u.exec(tail))) {
      tokens.push({ type: 'identifier', value: match[0] });
      position += match[0].length;
    } else
      throw new Error(
        `Unexpected character at position ${position + 1}. Use field names, numbers and arithmetic operators.`,
      );
    if (tokens.length > 2048) throw new Error('The calculation contains too many terms.');
  }
  let cursor = 0,
    nodes = 0;
  const node = (value) => {
    if (++nodes > 1024) throw new Error('The calculation contains too many terms.');
    return value;
  };
  const peek = () => tokens[cursor]?.type;
  const take = (type) => {
    if (peek() !== type) throw new Error(`Expected ${type} in the calculation.`);
    return tokens[cursor++];
  };
  const parse = (minimum = 0, depth = 0) => {
    if (depth > 48) throw new Error('The calculation is nested too deeply.');
    let left;
    const token = tokens[cursor++];
    if (!token) throw new Error('The calculation is incomplete.');
    if (token.type === 'number') left = node({ op: 'number', value: token.value });
    else if (token.type === 'field') left = node({ op: 'field', name: token.value });
    else if (token.type === 'identifier') {
      if (peek() !== '(') left = node({ op: 'field', name: token.value });
      else {
        take('(');
        const values = [];
        if (peek() !== ')')
          do {
            values.push(parse(0, depth + 1));
            if (peek() !== ',') break;
            take(',');
          } while (true);
        take(')');
        const name = token.value.toLowerCase();
        if (name === 'round') {
          if (
            values.length !== 2 ||
            values[1].op !== 'number' ||
            !Number.isInteger(values[1].value) ||
            values[1].value < 0 ||
            values[1].value > 12
          )
            throw new Error('Use round(value, digits) with 0 to 12 decimal places.');
          left = node({ op: 'round', value: values[0], digits: values[1].value });
        } else {
          const op = {
            sum: 'sum',
            product: 'product',
            min: 'minimum',
            max: 'maximum',
            average: 'average',
            avg: 'average',
          }[name];
          if (!op || !values.length)
            throw new Error('Use sum, product, min, max, average, or round with values.');
          left = node({ op, values });
        }
      }
    } else if (token.type === '(') {
      left = parse(0, depth + 1);
      take(')');
    } else if (token.type === '-') left = node({ op: 'negate', value: parse(3, depth + 1) });
    else if (token.type === '+') left = parse(3, depth + 1);
    else throw new Error('Expected a field name, number or parenthesized expression.');
    while (true) {
      const operator = peek(),
        precedence = { '+': 1, '-': 1, '*': 2, '/': 2 }[operator];
      if (precedence === undefined || precedence < minimum) break;
      cursor++;
      const right = parse(precedence + 1, depth + 1);
      left = node({
        op: { '+': 'add', '-': 'subtract', '*': 'multiply', '/': 'divide' }[operator],
        left,
        right,
      });
    }
    return left;
  };
  const result = parse();
  if (cursor !== tokens.length) throw new Error('Unexpected trailing calculation terms.');
  return result;
}

export function fieldOptions(source) {
  const rows = String(source)
    .split(/\r?\n/)
    .map((row) => row.trim())
    .filter(Boolean);
  if (!rows.length || rows.length > 500)
    throw new Error('Enter between 1 and 500 choices, one per line.');
  const seen = new Set();
  return rows.map((row) => {
    const separator = row.indexOf('=');
    const value = (separator < 0 ? row : row.slice(0, separator)).trim();
    const display = (separator < 0 ? row : row.slice(separator + 1)).trim();
    if (
      !value ||
      !display ||
      value.length > 1024 ||
      display.length > 2048 ||
      /[\u0000-\u001f\u007f]/.test(value + display) ||
      seen.has(value)
    )
      throw new Error('Use unique, nonempty choice values and labels.');
    seen.add(value);
    return { export: value, display };
  });
}
export function calculationFromDraft(draft, field) {
  if (!field) throw new Error('Select a text field for the calculation result.');
  const precision = Number(draft.formPrecision);
  if (!Number.isInteger(precision) || precision < 0 || precision > 12)
    throw new Error('Choose 0 to 12 decimal places.');
  const expression =
    draft.formCalculationKind === 'expression'
      ? compileCalculation(draft.formExpression)
      : {
          op: draft.formCalculationKind,
          values: String(draft.formInputs || '')
            .split(/\r?\n/)
            .map((name) => name.trim())
            .filter(Boolean)
            .map((name) => ({ op: 'field', name })),
        };
  if (
    !['sum', 'product', 'minimum', 'maximum', 'average', 'expression'].includes(
      draft.formCalculationKind,
    )
  )
    throw new Error('Choose a calculation operation.');
  if (expression.values && (!expression.values.length || expression.values.length > 500))
    throw new Error('Enter one to 500 input field names, one per line.');
  return { field, expression, precision, empty_as_zero: draft.formEmptyZero === true };
}

export function formatCalculation(expression, depth = 0) {
  if (depth > 64) throw new Error('The saved calculation is nested too deeply.');
  const format = (value) => formatCalculation(value, depth + 1);
  if (expression.op === 'number') return String(expression.value);
  if (expression.op === 'field') return `[${expression.name.replaceAll(']', ']]')}]`;
  if (expression.op === 'negate') return `-(${format(expression.value)})`;
  if (expression.op === 'round') return `round(${format(expression.value)}, ${expression.digits})`;
  const operator = { add: '+', subtract: '-', multiply: '*', divide: '/' }[expression.op];
  if (operator) return `(${format(expression.left)} ${operator} ${format(expression.right)})`;
  const name = {
    sum: 'sum',
    product: 'product',
    minimum: 'min',
    maximum: 'max',
    average: 'average',
  }[expression.op];
  if (name) return `${name}(${expression.values.map(format).join(', ')})`;
  throw new Error('Unsupported saved calculation.');
}
