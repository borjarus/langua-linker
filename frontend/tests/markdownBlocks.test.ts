import { describe, expect, it } from 'vitest'
import { parseBlocks, type MarkdownBlock } from '../src/services/markdownBlocks'

const item = (text: string, ...nested: MarkdownBlock[]) => ({ checked: null, blocks: [{ kind: 'paragraph', lines: [text] }, ...nested] })
const list = (ordered: boolean, start: number, ...items: unknown[]) => ({ kind: 'list', ordered, start, items })

describe('parseBlocks', () => {
  it('reads nested, numbered and task lists', () => {
    expect(parseBlocks('- a\n  - b\n    - c\n  - d\n- e\n  dalej')).toEqual([
      list(false, 1, item('a', list(false, 1, item('b', list(false, 1, item('c')) as MarkdownBlock), item('d')) as MarkdownBlock), item('e dalej')),
    ])
    expect(parseBlocks('3. a\n\n4. b\n   - c')).toEqual([list(true, 3, item('a'), item('b', list(false, 1, item('c')) as MarkdownBlock))])
    expect(parseBlocks('- [x] a\n- [ ] b')).toEqual([list(false, 1, { ...item('a'), checked: true }, { ...item('b'), checked: false })])
    expect(parseBlocks('bis zum\n31. Dezember')).toEqual([{ kind: 'paragraph', lines: ['bis zum', '31. Dezember'] }])
  })

  it('reads tables and fenced code', () => {
    expect(parseBlocks('| ich | bin |\n|:--|--:|\n| du | **bist** |\n| er |\n\nx')).toEqual([
      { kind: 'table', align: ['left', 'right'], header: ['ich', 'bin'], rows: [['du', '**bist**'], ['er', '']] },
      { kind: 'paragraph', lines: ['x'] },
    ])
    expect(parseBlocks('```de\n- a\n  b\n```\nx')).toEqual([{ kind: 'code', text: '- a\n  b' }, { kind: 'paragraph', lines: ['x'] }])
    expect(parseBlocks('a | b\nc')).toEqual([{ kind: 'paragraph', lines: ['a | b', 'c'] }])
  })

  it('reads headings, paragraphs with line breaks, lists, quotes and rules', () => {
    const source = [
      '## 1. Rozkład dźwiękowy',
      '',
      '**Gebirge** wymawia się [ɡəˈbɪʁɡə]',
      'druga linia',
      '',
      '- **Ge** – przedrostek',
      '- **birge** – Berg',
      '',
      '---',
      '',
      '> **„Wir wandern im Gebirge.”**',
      '> (Wędrujemy w górach.)',
    ].join('\n')
    expect(parseBlocks(source)).toEqual([
      { kind: 'heading', level: 2, text: '1. Rozkład dźwiękowy' },
      { kind: 'paragraph', lines: ['**Gebirge** wymawia się [ɡəˈbɪʁɡə]', 'druga linia'] },
      { kind: 'list', ordered: false, start: 1, items: [item('**Ge** – przedrostek'), item('**birge** – Berg')] },
      { kind: 'rule' },
      { kind: 'quote', blocks: [{ kind: 'paragraph', lines: ['**„Wir wandern im Gebirge.”**', '(Wędrujemy w górach.)'] }] },
    ])
  })

  it('keeps HTML-looking text as plain text and tolerates CRLF', () => {
    expect(parseBlocks('<b>x</b>\r\n\r\n#no heading')).toEqual([
      { kind: 'paragraph', lines: ['<b>x</b>'] },
      { kind: 'paragraph', lines: ['#no heading'] },
    ])
  })
})
