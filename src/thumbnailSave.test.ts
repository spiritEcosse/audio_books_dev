import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Autosave } from "./thumbnailSave";

describe("Autosave", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("runs only the latest job, after the delay", async () => {
    const autosave = new Autosave(500);
    const first = vi.fn(async () => {});
    const second = vi.fn(async () => {});
    autosave.schedule(first);
    autosave.schedule(second);
    expect(second).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(500);
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledTimes(1);
  });

  it("saves at once on flush and waits for a save that is running", async () => {
    const autosave = new Autosave(500);
    const done: string[] = [];
    let release = () => {};
    autosave.schedule(async () => {
      await new Promise<void>((resolve) => (release = resolve));
      done.push("first");
    });
    await vi.advanceTimersByTimeAsync(500);
    autosave.schedule(async () => {
      done.push("second");
    });
    const flushed = autosave.flush();
    await vi.advanceTimersByTimeAsync(0);
    expect(done).toEqual([]);
    release();
    await flushed;
    expect(done).toEqual(["first", "second"]);
  });

  it("does not keep a failure that was forgotten, even of a running save", async () => {
    const autosave = new Autosave(500);
    autosave.schedule(async () => {
      throw new Error("disk");
    });
    await expect(autosave.flush()).rejects.toThrow("disk");
    autosave.forgetFailure();
    await expect(autosave.flush()).resolves.toBeUndefined();
    let fail = () => {};
    autosave.schedule(
      () => new Promise<void>((_, reject) => (fail = () => reject(new Error("late")))),
    );
    await vi.advanceTimersByTimeAsync(500);
    autosave.forgetFailure();
    fail();
    await expect(autosave.flush()).resolves.toBeUndefined();
  });

  it("rejects while the last save fails and retries it", async () => {
    const autosave = new Autosave(500);
    let calls = 0;
    autosave.schedule(async () => {
      calls += 1;
      if (calls < 3) throw new Error("disk");
    });
    await expect(autosave.flush()).rejects.toThrow("disk");
    await expect(autosave.flush()).rejects.toThrow("disk");
    await expect(autosave.flush()).resolves.toBeUndefined();
    expect(calls).toBe(3);
  });
});
