/**
 * Decides which media results may be shown. Reads and operations finish in any order, and the user may have
 * opened another story meanwhile.
 */
export class MediaGate {
  private issued = 0;
  private applied = 0;

  /** Take it when a read starts, or when an operation's result arrives. */
  stamp(): number {
    this.issued += 1;
    return this.issued;
  }

  /**
   * True when the result is of the story on screen and nothing newer is shown already; it then counts as shown.
   *
   * @param shownStoryId null while no story is loaded.
   */
  accept(stamp: number, storyId: number, shownStoryId: number | null): boolean {
    if (storyId !== shownStoryId || stamp <= this.applied) return false;
    this.applied = stamp;
    return true;
  }
}
