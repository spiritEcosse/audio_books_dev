import { describe, expect, it } from "vitest";
import { MediaGate } from "./mediaGate";

describe("MediaGate", () => {
  it("ignores the result of a story that is not on screen", () => {
    const gate = new MediaGate();
    expect(gate.accept(gate.stamp(), 1, 2)).toBe(false);
    expect(gate.accept(gate.stamp(), 1, null)).toBe(false);
  });

  it("does not let an ignored result hold back an earlier read of the story on screen", () => {
    const gate = new MediaGate();
    const read = gate.stamp();
    gate.accept(gate.stamp(), 1, 2);
    expect(gate.accept(read, 2, 2)).toBe(true);
  });

  it("drops a read that was started before what is shown", () => {
    const gate = new MediaGate();
    const read = gate.stamp();
    expect(gate.accept(gate.stamp(), 1, 1)).toBe(true);
    expect(gate.accept(read, 1, 1)).toBe(false);
  });

  it("applies reads that finish in the order they started", () => {
    const gate = new MediaGate();
    const first = gate.stamp();
    const second = gate.stamp();
    expect(gate.accept(first, 1, 1)).toBe(true);
    expect(gate.accept(second, 1, 1)).toBe(true);
  });
});
