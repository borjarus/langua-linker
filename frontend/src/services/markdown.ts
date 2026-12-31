/**
 * Inline Markdown: `**bold**`, `__bold__`, `*italic*`, `_italic_` (only around whole words, so
 * `snake_case` stays), `~~strikethrough~~` (a single `~` is text), `` `code` ``, `[links](url)` and
 * `![images](url)`. Links and images show their text only: nothing navigates out of the app.
 * No HTML is produced — the result is styled runs of plain text, rendered with Svelte text nodes.
 * Unmatched markers stay literal; a backslash makes the punctuation after it literal.
 *
 * Indices are UTF-16 offsets into the **source** text (word links store ranges in the source,
 * markers included), so runs can be intersected with link ranges.
 */

export interface StyledRun {
  /** Source range of the visible text (markers excluded). */
  start: number
  end: number
  text: string
  bold: boolean
  italic: boolean
  strike: boolean
  code: boolean
  link: boolean
}

const STYLES = ['bold', 'italic', 'strike', 'code', 'link'] as const
type Style = (typeof STYLES)[number]
type Marks = Record<Style | 'hidden', boolean[]>

const ESCAPABLE = /[!-/:-@[-`{-~]/u
const WORD_CHAR = /[\p{L}\p{M}\p{N}]/u
/** `[text](url)` or `![alt](url "title")`; the text has no brackets, so `[x]` transcriptions stay. */
const LINK = /!?\[([^[\]\n]+)\]\((?:[^\s()]|\([^\s()]*\))+(?:\s+"[^"\n]*")?\)/gu

function isSpace(char: string | undefined): boolean {
  return char === undefined || /\s/u.test(char)
}

function mark(text: string): Marks {
  const length = text.length
  const none = () => Array<boolean>(length).fill(false)
  const marks: Marks = { hidden: none(), bold: none(), italic: none(), strike: none(), code: none(), link: none() }
  // Escapes: the backslash is hidden, the next character is literal.
  const literal = Array<boolean>(length).fill(false)
  for (let index = 0; index < length - 1; index += 1) {
    if (text[index] === '\\' && ESCAPABLE.test(text[index + 1] ?? '') && !literal[index]) {
      marks.hidden[index] = true
      literal[index + 1] = true
    }
  }
  const free = (index: number) => !marks.hidden[index] && !literal[index]

  // Code spans first: everything inside is literal, backslashes included.
  for (let index = 0; index < length; index += 1) {
    if (text[index] !== '`' || !free(index)) continue
    let size = 1
    while (text[index + size] === '`') size += 1
    let close = index + size
    while (close < length) {
      if (text[close] !== '`') {
        close += 1
        continue
      }
      let run = 1
      while (text[close + run] === '`') run += 1
      if (run === size) break
      close += run
    }
    if (close >= length) {
      index += size - 1
      continue
    }
    for (let offset = 0; offset < size; offset += 1) {
      marks.hidden[index + offset] = true
      marks.hidden[close + offset] = true
    }
    for (let inner = index + size; inner < close; inner += 1) {
      marks.hidden[inner] = false
      marks.code[inner] = true
      literal[inner] = true
    }
    index = close + size - 1
  }

  for (const match of text.matchAll(LINK)) {
    const from = match.index + match[0].indexOf('[')
    const to = from + 1 + match[1]!.length
    const end = match.index + match[0].length
    if (!free(match.index) || !free(from) || !free(to) || marks.code[end - 1]) continue
    for (let index = match.index; index <= from; index += 1) marks.hidden[index] = true
    for (let index = from + 1; index < to; index += 1) marks.link[index] = true
    for (let index = to; index < end; index += 1) marks.hidden[index] = true
  }

  // A still-unused marker character next to a single marker makes it part of a run (`**`).
  const adjacent = (index: number, marker: string) => text[index] === marker && free(index)

  // Pairs of a marker; content non-empty and not starting/ending with whitespace.
  const pairs = (marker: string, style: Style) => {
    const size = marker.length
    const char = marker[0]!
    // `_` inside a word is a letter of it (`snake_case`), not a marker.
    const inWord = (index: number) => marker === '_' && WORD_CHAR.test(text[index] ?? '')
    let index = 0
    while (index <= length - size) {
      const opens =
        text.startsWith(marker, index) &&
        [...Array(size).keys()].every((offset) => free(index + offset)) &&
        !isSpace(text[index + size]) &&
        !inWord(index - 1) &&
        // A single marker must not be half of a double one.
        (size === 2 || !(adjacent(index - 1, marker) || adjacent(index + 1, marker)))
      if (!opens) {
        index += 1
        continue
      }
      let close = -1
      for (let candidate = index + size + 1; candidate <= length - size; candidate += 1) {
        const closes =
          text.startsWith(marker, candidate) &&
          [...Array(size).keys()].every((offset) => free(candidate + offset)) &&
          !isSpace(text[candidate - 1]) &&
          !inWord(candidate + size) &&
          // `***` closing an inner italic: the bold closes on the last two stars.
          (size === 2 ? text[candidate + 2] !== char : !(adjacent(candidate - 1, marker) || adjacent(candidate + 1, marker)))
        if (closes) {
          close = candidate
          break
        }
      }
      if (close < 0) {
        index += 1
        continue
      }
      for (let offset = 0; offset < size; offset += 1) {
        marks.hidden[index + offset] = true
        marks.hidden[close + offset] = true
      }
      for (let inner = index + size; inner < close; inner += 1) marks[style][inner] = true
      index = close + size
    }
  }
  pairs('**', 'bold')
  pairs('__', 'bold')
  pairs('~~', 'strike')
  pairs('*', 'italic')
  pairs('_', 'italic')
  return marks
}

/** Visible text split into runs of equal style. */
export function inlineRuns(text: string): StyledRun[] {
  const marks = mark(text)
  const runs: StyledRun[] = []
  for (let index = 0; index < text.length; index += 1) {
    if (marks.hidden[index]) continue
    const char = text[index] ?? ''
    const style = Object.fromEntries(STYLES.map((name) => [name, marks[name][index] === true])) as Record<Style, boolean>
    const last = runs.at(-1)
    if (last && last.end === index && STYLES.every((name) => last[name] === style[name])) {
      last.end = index + 1
      last.text += char
    } else {
      runs.push({ start: index, end: index + 1, text: char, ...style })
    }
  }
  return runs
}

/** The text without Markdown markers (speech, plain labels). */
export function stripInlineMarkdown(text: string): string {
  return inlineRuns(text)
    .map((run) => run.text)
    .join('')
}

/** IPA transcriptions written between slashes, e.g. `/hiːz/`. */
const IPA = /(^|\s)\/[^/\n]+\/(?=$|[\s.,;:!?)])/gu

/**
 * The text to read aloud: the bold part when the card marks one (`**he's** /hiːz/` → `he's`),
 * otherwise the whole visible text; IPA between slashes is never read.
 */
export function speechText(text: string): string {
  const runs = inlineRuns(text)
  const spoken = runs.some((run) => run.bold)
    ? // Separate bold parts get a space; a bold part split only by style (`**a *b***`) stays whole.
      runs.map((run) => (run.bold ? run.text : ' ')).join('')
    : runs.map((run) => run.text).join('')
  return spoken.replace(IPA, '$1').replace(/\s+/gu, ' ').trim()
}
