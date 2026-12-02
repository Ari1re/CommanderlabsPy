// A card being dragged from the side panel (Scryfall search, Card lookup,
// Suggestions) into the deck on the Cards tab. The browser's own drag data
// can't be read until the drop, so the deck editor reads this to show
// where it would go ("Add to Sideboard") while hovering.

export interface DraggedCard {
  name: string;
  /** A specific printing (Scryfall searches by printing). */
  set_code?: string | null;
  collector_number?: string | null;
}

export const cardDrag = $state<{ card: DraggedCard | null }>({ card: null });

/** `ondragstart` for a card in the side panel. */
export function startCardDrag(ev: DragEvent, card: DraggedCard) {
  cardDrag.card = card;
  ev.dataTransfer?.setData('text/plain', card.name);
  if (ev.dataTransfer) ev.dataTransfer.effectAllowed = 'copy';
}

export function endCardDrag() {
  cardDrag.card = null;
}
