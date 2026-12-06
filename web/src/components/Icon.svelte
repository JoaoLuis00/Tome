<script lang="ts">
  export type IconName =
    | 'sidebar'
    | 'search'
    | 'sun'
    | 'moon'
    | 'bell'
    | 'settings'
    | 'plus'
    | 'minus'
    | 'close'
    | 'refresh'
    | 'more'
    | 'star'
    | 'star-filled'
    | 'arrow-up-right'
    | 'download'
    | 'trash'
    | 'calendar'
    | 'bank'
    | 'candlestick'
    | 'biotech'
    | 'wallet'
    | 'table'
    | 'layers';

  interface Props {
    name: IconName;
    size?: number;
    class?: string;
  }

  let { name, size = 15, class: className = '' }: Props = $props();
</script>

<svg
  class="tome-icon {className}"
  width={size}
  height={size}
  viewBox="0 0 16 16"
  fill="none"
  stroke="currentColor"
  stroke-width="1.5"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  {#if name === 'sidebar'}
    <rect x="2" y="2.5" width="12" height="11" rx="1.75" />
    <line x1="6" y1="2.5" x2="6" y2="13.5" />
  {:else if name === 'search'}
    <circle cx="7.2" cy="7.2" r="4.7" />
    <line x1="10.7" y1="10.7" x2="14" y2="14" />
  {:else if name === 'sun'}
    <circle cx="8" cy="8" r="3" />
    <line x1="8" y1="1.8" x2="8" y2="3.2" />
    <line x1="8" y1="12.8" x2="8" y2="14.2" />
    <line x1="1.8" y1="8" x2="3.2" y2="8" />
    <line x1="12.8" y1="8" x2="14.2" y2="8" />
    <line x1="3.6" y1="3.6" x2="4.6" y2="4.6" />
    <line x1="11.4" y1="11.4" x2="12.4" y2="12.4" />
    <line x1="12.4" y1="3.6" x2="11.4" y2="4.6" />
    <line x1="4.6" y1="11.4" x2="3.6" y2="12.4" />
  {:else if name === 'moon'}
    <path d="M13.2 9.9A5.5 5.5 0 0 1 6.1 2.8a5.5 5.5 0 1 0 7.1 7.1Z" />
  {:else if name === 'bell'}
    <path d="M12.3 10.5c-.6-.6-1-1.3-1-3.1a3.3 3.3 0 1 0-6.6 0c0 1.8-.4 2.5-1 3.1-.3.3-.1.9.4.9h7.8c.5 0 .7-.6.4-.9Z" />
    <path d="M6.6 13.2a1.6 1.6 0 0 0 2.8 0" />
  {:else if name === 'settings'}
    <circle cx="8" cy="8" r="2.2" />
    <path d="M11.95 8a5 5 0 0 0-.1-.9l1.3-1-.9-1.6-1.5.5a4.8 4.8 0 0 0-1.5-.9L8.95 2.5H7.05l-.3 1.6a4.8 4.8 0 0 0-1.5.9l-1.5-.5-.9 1.6 1.3 1a4.7 4.7 0 0 0 0 1.8l-1.3 1 .9 1.6 1.5-.5a4.8 4.8 0 0 0 1.5.9l.3 1.6H8.95l.3-1.6a4.8 4.8 0 0 0 1.5-.9l1.5.5.9-1.6-1.3-1c.1-.3.1-.6.1-.9Z" />
  {:else if name === 'plus'}
    <line x1="8" y1="3" x2="8" y2="13" />
    <line x1="3" y1="8" x2="13" y2="8" />
  {:else if name === 'minus'}
    <line x1="3" y1="8" x2="13" y2="8" />
  {:else if name === 'close'}
    <line x1="4" y1="4" x2="12" y2="12" />
    <line x1="12" y1="4" x2="4" y2="12" />
  {:else if name === 'refresh'}
    <path d="M13.2 8a5.2 5.2 0 1 1-1.4-3.6" />
    <polyline points="12.5 2.4 12.2 5.1 9.5 4.8" />
  {:else if name === 'more'}
    <circle cx="3.5" cy="8" r="1" fill="currentColor" stroke="none" />
    <circle cx="8" cy="8" r="1" fill="currentColor" stroke="none" />
    <circle cx="12.5" cy="8" r="1" fill="currentColor" stroke="none" />
  {:else if name === 'star'}
    <polygon points="8 2.2 9.8 5.9 13.8 6.4 10.9 9.2 11.6 13.2 8 11.3 4.4 13.2 5.1 9.2 2.2 6.4 6.2 5.9 8 2.2" />
  {:else if name === 'star-filled'}
    <polygon
      fill="currentColor"
      points="8 2.2 9.8 5.9 13.8 6.4 10.9 9.2 11.6 13.2 8 11.3 4.4 13.2 5.1 9.2 2.2 6.4 6.2 5.9 8 2.2"
    />
  {:else if name === 'arrow-up-right'}
    <line x1="4.5" y1="11.5" x2="11.5" y2="4.5" />
    <polyline points="6 4.5 11.5 4.5 11.5 10" />
  {:else if name === 'download'}
    <path d="M8 2.5v7.5" />
    <polyline points="5 7.2 8 10.2 11 7.2" />
    <path d="M2.8 12.8h10.4" />
  {:else if name === 'trash'}
    <polyline points="3 4.5 13 4.5" />
    <path d="M5.5 4.5V3.2c0-.4.3-.7.7-.7h3.6c.4 0 .7.3.7.7v1.3" />
    <path d="M4.3 4.5l.6 8.3c0 .4.4.7.8.7h4.6c.4 0 .8-.3.8-.7l.6-8.3" />
  {:else if name === 'calendar'}
    <rect x="2.2" y="3.5" width="11.6" height="10.3" rx="1.5" />
    <line x1="2.2" y1="6.8" x2="13.8" y2="6.8" />
    <line x1="5.2" y1="2" x2="5.2" y2="4.4" />
    <line x1="10.8" y1="2" x2="10.8" y2="4.4" />
  {:else if name === 'bank'}
    <path d="M2.2 6.2L8 2.6l5.8 3.6" />
    <line x1="2.5" y1="6.5" x2="13.5" y2="6.5" />
    <line x1="4.2" y1="6.5" x2="4.2" y2="12.2" />
    <line x1="8" y1="6.5" x2="8" y2="12.2" />
    <line x1="11.8" y1="6.5" x2="11.8" y2="12.2" />
    <line x1="2" y1="13.2" x2="14" y2="13.2" />
  {:else if name === 'candlestick'}
    <line x1="5" y1="2.2" x2="5" y2="4.6" />
    <rect x="3.4" y="4.6" width="3.2" height="5.4" rx="0.6" />
    <line x1="5" y1="10" x2="5" y2="13.6" />
    <line x1="11" y1="2.4" x2="11" y2="6" />
    <rect x="9.4" y="6" width="3.2" height="5.2" rx="0.6" />
    <line x1="11" y1="11.2" x2="11" y2="13.8" />
  {:else if name === 'biotech'}
    <line x1="6" y1="2.2" x2="10" y2="2.2" />
    <path d="M6.8 2.2v3.6L3.4 11.8a1.4 1.4 0 0 0 1.2 2.1h6.8a1.4 1.4 0 0 0 1.2-2.1L9.2 5.8V2.2" />
    <line x1="4.9" y1="10.2" x2="11.1" y2="10.2" />
  {:else if name === 'wallet'}
    <rect x="2" y="3.5" width="12" height="9.2" rx="1.6" />
    <path d="M10.2 7.2H14v2.2h-3.8a1.1 1.1 0 0 1 0-2.2Z" />
  {:else if name === 'table'}
    <rect x="2" y="2.5" width="12" height="11" rx="1.5" />
    <line x1="2" y1="6.2" x2="14" y2="6.2" />
    <line x1="2" y1="9.8" x2="14" y2="9.8" />
    <line x1="6.5" y1="6.2" x2="6.5" y2="13.5" />
  {:else if name === 'layers'}
    <polygon points="8 2.2 14 5.4 8 8.6 2 5.4 8 2.2" />
    <polyline points="2 8.4 8 11.6 14 8.4" />
    <polyline points="2 11.2 8 14.2 14 11.2" />
  {/if}
</svg>
