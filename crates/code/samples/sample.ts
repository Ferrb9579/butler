import { readFile } from "node:fs/promises";

export type Status = "open" | "closed" | null;

/** One thread of a project. */
export interface Thread<T extends object = {}> {
  readonly id: number;
  title?: string;
  status: Status;
  extra: Map<string, T>;
}

const MAX_TITLE = 80;

export class Threads extends EventTarget {
  #known = new Map<number, Thread>();

  async load(path: string, limit = 10): Promise<Thread[]> {
    const text = await readFile(path, "utf8");
    const all = JSON.parse(text) as Thread[];
    for (const thread of all.slice(0, limit)) {
      // The newest one counts.
      this.#known.set(thread.id, thread);
    }
    return all.filter((thread) => thread.title !== undefined);
  }

  name(thread: Thread): string {
    return `#${thread.id}: ${thread.title ?? "untitled"}`.slice(0, MAX_TITLE);
  }
}
