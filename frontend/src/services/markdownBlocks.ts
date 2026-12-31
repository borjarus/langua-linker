/**
 * Block Markdown of grammar tips and extended associations: `#`–`######` headings, paragraphs,
 * nested bullet, numbered and task lists, `>` quotes (nested blocks), tables, fenced code and
 * `---` rules. Lines inside a paragraph or quote keep their breaks.
 * Inline text goes through `inlineRuns`; nothing becomes HTML, so the result is rendered with
 * Svelte text nodes only.
 */

export type CellAlign = 'left' | 'center' | 'right' | null

export interface MarkdownListItem {
  /** State of a task item (`- [x]`); `null` for an ordinary item. */
  checked: boolean | null
  blocks: MarkdownBlock[]
}

export type MarkdownBlock =
  | { kind: 'heading'; level: number; text: string }
  | { kind: 'paragraph'; lines: string[] }
  | { kind: 'list'; ordered: boolean; start: number; items: MarkdownListItem[] }
  | { kind: 'quote'; blocks: MarkdownBlock[] }
  | { kind: 'code'; text: string }
  | { kind: 'table'; align: CellAlign[]; header: string[]; rows: string[][] }
  | { kind: 'rule' }

const HEADING = /^(#{1,6})\s+(.*)$/u
const ITEM = /^(?:[-*+]|(\d{1,9})[.)])\s+(.*)$/u
const TASK = /^\[([ xX])\]\s+(.*)$/su
const RULE = /^(?:(?:-\s*){3,}|(?:\*\s*){3,}|(?:_\s*){3,})$/u
const QUOTE = /^>\s?(.*)$/u
const FENCE = /^(`{3,}|~{3,})[^`~]*$/u
const TABLE_RULE = /^\|?\s*:?-+:?\s*(?:\|\s*:?-+:?\s*)*\|?$/u
/** Deeper nesting is shown as text; real content has two or three levels. */
const MAX_DEPTH = 8

const indentOf = (line: string) => line.length - line.trimStart().length

/** Cells of a table row; `\|` stays inside its cell. */
function cells(line: string): string[] {
  const inner = line.replace(/^\|/u, '').replace(/(?<!\\)\|$/u, '')
  return inner.split(/(?<!\\)\|/u).map((cell) => cell.trim())
}

function cellAlign(rule: string): CellAlign {
  const left = rule.startsWith(':')
  const right = rule.endsWith(':')
  if (left && right) return 'center'
  if (right) return 'right'
  return left ? 'left' : null
}

export function parseBlocks(source: string): MarkdownBlock[] {
  const lines = source
    .normalize('NFC')
    .replace(/\r\n?/gu, '\n')
    .split('\n')
    .map((line) => line.replace(/^[ \t]+/u, (space) => space.replaceAll('\t', '    ')))
  return parseLines(lines, 0)
}

function parseLines(lines: string[], depth: number): MarkdownBlock[] {
  const blocks: MarkdownBlock[] = []
  const at = (position: number) => (lines[position] ?? '').trim()
  const isTable = (position: number) => {
    const rule = at(position + 1)
    return at(position).includes('|') && rule.includes('|') && TABLE_RULE.test(rule) && cells(at(position)).length === cells(rule).length
  }
  let index = 0

  const list = (ordered: boolean, start: number): MarkdownBlock => {
    const base = indentOf(lines[index] ?? '')
    const items: MarkdownListItem[] = []
    while (index < lines.length) {
      const match = RULE.test(at(index)) ? null : ITEM.exec(at(index))
      if (!match || (match[1] !== undefined) !== ordered || indentOf(lines[index] ?? '') < base) break
      const task = TASK.exec(match[2]!)
      const own = [task ? task[2]! : match[2]!]
      index += 1
      /** Indent of the first line under the item: the left edge of its nested content. */
      let edge: number | null = null
      while (index < lines.length) {
        let next = index
        while (next < lines.length && at(next) === '') next += 1
        if (next >= lines.length) break
        const line = lines[next] ?? ''
        const indent = indentOf(line)
        // One extra space is a sloppy sibling, two or more nest.
        if (indent <= base || (indent === base + 1 && (next > index || ITEM.test(line.trim())))) break
        edge ??= indent
        for (; index < next; index += 1) own.push('')
        own.push(line.slice(Math.min(edge, indent)))
        index += 1
      }
      // An indented line continues the text of its item, without a break.
      const inner = parseLines(own, depth + 1).map((block) => (block.kind === 'paragraph' ? { ...block, lines: [block.lines.join(' ')] } : block))
      items.push({ checked: task ? task[1] !== ' ' : null, blocks: inner })
      // Blank lines between items do not end the list.
      let next = index
      while (next < lines.length && at(next) === '') next += 1
      const following = ITEM.exec(at(next))
      if (next > index && following && !RULE.test(at(next)) && (following[1] !== undefined) === ordered && indentOf(lines[next] ?? '') >= base) index = next
    }
    return { kind: 'list', ordered, start, items }
  }

  while (index < lines.length) {
    const line = at(index)
    if (line === '') {
      index += 1
      continue
    }
    const fence = FENCE.exec(line)
    if (fence) {
      const edge = indentOf(lines[index] ?? '')
      const code: string[] = []
      index += 1
      const closes = (text: string) => text.startsWith(fence[1]!) && text.replaceAll(fence[1]![0]!, '') === ''
      while (index < lines.length && !closes(at(index))) {
        const current = lines[index] ?? ''
        code.push(current.slice(Math.min(edge, indentOf(current))))
        index += 1
      }
      index += 1
      blocks.push({ kind: 'code', text: code.join('\n') })
      continue
    }
    const heading = HEADING.exec(line)
    if (heading) {
      blocks.push({ kind: 'heading', level: heading[1]!.length, text: heading[2]!.replace(/\s+#+$/u, '').trim() })
      index += 1
      continue
    }
    if (RULE.test(line)) {
      blocks.push({ kind: 'rule' })
      index += 1
      continue
    }
    if (depth < MAX_DEPTH && QUOTE.test(line)) {
      const inner: string[] = []
      while (index < lines.length) {
        const match = QUOTE.exec(at(index))
        if (!match) break
        inner.push(match[1] ?? '')
        index += 1
      }
      blocks.push({ kind: 'quote', blocks: parseLines(inner, depth + 1) })
      continue
    }
    const item = depth < MAX_DEPTH ? ITEM.exec(line) : null
    if (item) {
      blocks.push(list(item[1] !== undefined, Number(item[1] ?? 1)))
      continue
    }
    if (isTable(index)) {
      const header = cells(line)
      const align = cells(at(index + 1)).map(cellAlign)
      const rows: string[][] = []
      index += 2
      while (index < lines.length && at(index).includes('|')) {
        const row = cells(at(index))
        rows.push(header.map((_, column) => row[column] ?? ''))
        index += 1
      }
      blocks.push({ kind: 'table', align, header, rows })
      continue
    }
    const paragraph: string[] = [line]
    index += 1
    while (index < lines.length) {
      const current = at(index)
      if (current === '' || HEADING.test(current) || RULE.test(current) || QUOTE.test(current) || FENCE.test(current) || isTable(index)) break
      // Inside a paragraph only "1." starts a numbered list: "31. Dezember" is a date.
      const starts = ITEM.exec(current)
      if (starts && (starts[1] === undefined || starts[1] === '1')) break
      paragraph.push(current)
      index += 1
    }
    // A backslash at the end of a line is a line break; every line already breaks.
    blocks.push({ kind: 'paragraph', lines: paragraph.map((text, position) => (position < paragraph.length - 1 ? text.replace(/\\$/u, '') : text)) })
  }
  return blocks
}
