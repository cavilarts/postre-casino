/**
 * Horizontal offset of board card `index` from the board's centre once `count` cards
 * are showing. The board is a centred row, so a new card's slot is measured against
 * the final row, not the cards already on the table.
 */
export function boardSlotOffset(index: number, count: number, pitch: number): number {
  return (index - (count - 1) / 2) * pitch;
}
