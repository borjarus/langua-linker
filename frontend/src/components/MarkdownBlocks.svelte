<script lang="ts">
  import type { MarkdownBlock } from '../services/markdownBlocks'
  import RichText from './RichText.svelte'
  import MarkdownBlocks from './MarkdownBlocks.svelte'

  /** Parsed block Markdown, rendered as text nodes (never HTML). Headings start below the card's h3. */
  let { blocks }: { blocks: MarkdownBlock[] } = $props()
</script>

{#each blocks as block, index (index)}
  {#if block.kind === 'heading'}
    {#if block.level <= 2}
      <h4 class="md-heading"><RichText text={block.text} /></h4>
    {:else}
      <h5 class="md-heading md-minor"><RichText text={block.text} /></h5>
    {/if}
  {:else if block.kind === 'paragraph'}
    <p class="md-paragraph">
      {#each block.lines as line, lineIndex (lineIndex)}{#if lineIndex > 0}<br />{/if}<RichText text={line} />{/each}
    </p>
  {:else if block.kind === 'list'}
    <svelte:element this={block.ordered ? 'ol' : 'ul'} class="md-list" start={block.ordered && block.start !== 1 ? block.start : undefined}>
      {#each block.items as item, itemIndex (itemIndex)}
        <li class:md-task={item.checked !== null}>
          {#if item.checked !== null}<span class="md-check">{item.checked ? '☑' : '☐'}</span>{/if}
          <MarkdownBlocks blocks={item.blocks} />
        </li>
      {/each}
    </svelte:element>
  {:else if block.kind === 'code'}
    <pre class="md-code"><code>{block.text}</code></pre>
  {:else if block.kind === 'table'}
    <div class="md-table">
      <table>
        <thead>
          <tr>
            {#each block.header as cell, column (column)}<th scope="col" style:text-align={block.align[column]}><RichText text={cell} /></th>{/each}
          </tr>
        </thead>
        <tbody>
          {#each block.rows as row, rowIndex (rowIndex)}
            <tr>
              {#each row as cell, column (column)}<td style:text-align={block.align[column]}><RichText text={cell} /></td>{/each}
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else if block.kind === 'quote'}
    <blockquote class="md-quote"><MarkdownBlocks blocks={block.blocks} /></blockquote>
  {:else}
    <hr class="md-rule" />
  {/if}
{/each}

<style>
  .md-heading {
    margin: var(--space-3) 0 var(--space-2);
    font-size: 1rem;
    line-height: 1.3;
  }

  .md-minor {
    font-size: 0.95rem;
  }

  .md-paragraph {
    margin: 0 0 var(--space-2);
    line-height: 1.5;
  }

  .md-list {
    margin: 0 0 var(--space-2);
    padding-inline-start: 1.25rem;
    line-height: 1.5;
  }

  .md-list :global(.md-paragraph),
  .md-list :global(.md-list) {
    margin-bottom: 0;
  }

  .md-task {
    list-style: none;
  }

  .md-check {
    float: inline-start;
    margin-inline-start: -1.25rem;
  }

  .md-code {
    margin: 0 0 var(--space-2);
    padding: var(--space-2) var(--space-3);
    overflow-x: auto;
    border-radius: var(--radius-sm);
    background: var(--color-surface-sunken);
    font-size: 0.92em;
  }

  .md-table {
    margin: 0 0 var(--space-2);
    overflow-x: auto;
  }

  .md-table table {
    border-collapse: collapse;
  }

  .md-table th,
  .md-table td {
    padding: var(--space-1) var(--space-2);
    border: 1px solid var(--color-border);
    text-align: start;
    overflow-wrap: normal;
  }

  .md-quote {
    margin: 0 0 var(--space-2);
    padding: var(--space-2) var(--space-3);
    border-inline-start: 3px solid var(--color-primary);
    border-radius: var(--radius-sm);
    background: var(--color-surface-sunken);
  }

  .md-quote :global(.md-paragraph:last-child) {
    margin-bottom: 0;
  }

  .md-rule {
    margin: var(--space-3) 0;
    border: 0;
    border-top: 1px solid var(--color-border);
  }
</style>
