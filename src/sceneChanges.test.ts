import { describe, expect, it } from "vitest";
import type { Message, Scene, SceneChanges } from "./api";
import { NONE_OPEN, toggleCard } from "./sceneCards";
import { type LinePart, changeLine, changedByReply, unseenMarks, withMarks } from "./sceneChanges";

const scenes = (count: number): Scene[] =>
  Array.from({ length: count }, (_, position) => ({ id: 100 + position, position, text: "", image_prompt: "" }));
const changes = (extra: Partial<SceneChanges>): SceneChanges => ({
  edited: [],
  added: [],
  moved: [],
  removed: [],
  undo_revision_id: 1,
  ...extra,
});
const text = (line: readonly LinePart[]) =>
  line.map((part) => (typeof part === "string" ? part : `[${part.number}]`)).join("");
const reply = (id: number, extra: Partial<Message>): Message => ({
  id,
  role: "assistant",
  content: "",
  scenes_changed: true,
  changes: null,
  rejected: false,
  ...extra,
});

describe("changed scenes", () => {
  it("names scenes by their current numbers", () => {
    const line = changeLine(changes({ edited: [103, 101] }), scenes(5));
    expect(text(line)).toBe("изменены сцены [2] и [4]");
    expect(line).toContainEqual({ id: 101, number: 2 });
  });

  it("agrees each group with its count and says the noun once", () => {
    const line = changeLine(changes({ edited: [101], added: [102], removed: [5] }), scenes(5));
    expect(text(line)).toBe("изменена сцена [2], добавлена [3], удалена бывшая 5");
    const moved = changeLine(changes({ moved: [100, 101, 102], removed: [7, 6] }), scenes(5));
    expect(text(moved)).toBe("перемещены сцены [1], [2] и [3], удалены бывшие 6 и 7");
  });

  it("says that a removed number is an old one when current numbers stand beside it", () => {
    // Of three scenes the second was deleted and the third, now the second, edited.
    const left = scenes(3)
      .filter((scene) => scene.position !== 1)
      .map((scene, position) => ({ ...scene, position }));
    expect(text(changeLine(changes({ edited: [102], removed: [2] }), left))).toBe(
      "изменена сцена [2], удалена бывшая 2",
    );
  });

  it("keeps removed numbers as plain text", () => {
    const line = changeLine(changes({ removed: [9] }), scenes(2));
    expect(text(line)).toBe("удалена сцена 9");
    expect(line.every((part) => typeof part === "string")).toBe(true);
  });

  it("leaves out scenes that no longer exist", () => {
    expect(text(changeLine(changes({ edited: [101, 999] }), scenes(3)))).toBe("изменена сцена [2]");
    expect(changeLine(changes({ added: [999] }), scenes(3))).toEqual([]);
  });

  it("counts many new scenes instead of listing them", () => {
    const first = (count: number) =>
      text(changeLine(changes({ added: scenes(count).map((scene) => scene.id) }), scenes(count)));
    expect(first(3)).toBe("добавлены сцены [1], [2] и [3]");
    expect(first(6)).toBe("добавлено 6 сцен");
    expect(first(12)).toBe("добавлено 12 сцен");
    expect(first(21)).toBe("добавлена 21 сцена");
    expect(first(22)).toBe("добавлено 22 сцены");
  });

  it("collects the scenes of replies that have just arrived", () => {
    const messages = [
      reply(1, { changes: changes({ edited: [1] }) }),
      reply(2, { role: "user" }),
      reply(3, { changes: changes({ edited: [2], added: [3], moved: [4], removed: [5] }) }),
    ];
    expect(changedByReply(messages, 1)).toEqual([2, 3, 4]);
    expect(changedByReply(messages, 3)).toEqual([]);
  });

  it("keeps marks by story until the card is open", () => {
    const marks = withMarks(withMarks(new Map(), 1, [1]), 1, [2]);
    const own = marks.get(1) ?? new Set<number>();
    expect([...own]).toEqual([1, 2]);
    expect(marks.has(2)).toBe(false);
    expect(unseenMarks(own, NONE_OPEN)).toBe(own);
    expect([...unseenMarks(own, toggleCard(NONE_OPEN, 1))]).toEqual([2]);
    expect([...unseenMarks(own, { all: true, ids: new Set([2]) })]).toEqual([2]);
  });
});
