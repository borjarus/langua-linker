<script lang="ts">
  import { parseBlocks } from '../services/markdownBlocks'
  import MarkdownBlocks from './MarkdownBlocks.svelte'

  /** Block Markdown (paragraphs, lists, tables, headings, inline styles) rendered as text nodes, never HTML. */
  let { text, lang }: { text: string; lang?: string } = $props()
  const blocks = $derived(parseBlocks(text.normalize('NFC')))
</script>

<div class="markdown" {lang} dir="auto"><MarkdownBlocks {blocks} /></div>

<style>
  .markdown {
    overflow-wrap: anywhere;
  }

  .markdown > :global(:first-child) {
    margin-top: 0;
  }

  .markdown > :global(:last-child) {
    margin-bottom: 0;
  }
</style>
