import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ImageReads } from "./imageReads";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

it("reads at once, then at most once every three seconds", async () => {
  const read = vi.fn(async () => {});
  const reads = new ImageReads(read);
  reads.changed("a");
  await vi.advanceTimersByTimeAsync(0);
  expect(read).toHaveBeenCalledTimes(1);
  reads.changed("a");
  reads.changed("a");
  await vi.advanceTimersByTimeAsync(2999);
  expect(read).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(1);
  expect(read).toHaveBeenCalledTimes(2);
  // Another session does not wait for this one.
  reads.changed("b");
  await vi.advanceTimersByTimeAsync(0);
  expect(read).toHaveBeenLastCalledWith("b");
});

it("waits out a slow read, then reads what changed meanwhile", async () => {
  let running = 0;
  const read = vi.fn(async () => {
    expect(++running).toBe(1);
    await new Promise((done) => setTimeout(done, 40_000));
    running--;
  });
  const reads = new ImageReads(read);
  reads.changed("a");
  for (let i = 0; i < 19; i++) {
    await vi.advanceTimersByTimeAsync(2000);
    reads.changed("a");
  }
  expect(read).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(5000);
  expect(read).toHaveBeenCalledTimes(2);
});

it("goes on reading after a read fails", async () => {
  const error = vi.spyOn(console, "error").mockImplementation(() => {});
  const read = vi.fn().mockRejectedValueOnce("window busy").mockResolvedValue(undefined);
  const reads = new ImageReads(read);
  reads.changed("a");
  await vi.advanceTimersByTimeAsync(0);
  reads.changed("a");
  await vi.advanceTimersByTimeAsync(3000);
  expect(read).toHaveBeenCalledTimes(2);
  error.mockRestore();
});
