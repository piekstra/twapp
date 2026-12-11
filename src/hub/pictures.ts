import { invoke } from "@tauri-apps/api/core";
import { imageMimeType } from "../utils/file";
import { hubApi, type TurnImage } from "./api";

/** A picture ready to draw. */
export interface Picture {
  src: string;
  /** Why its file could not be read, when this is the copy the agent saw. */
  missing?: string;
}

/** Loaded pictures, so a tile and its preview show the same one and switching
 * sessions does not read it again; the oldest go past either limit. */
const loaded = new Map<string, { picture: Promise<Picture>; size: number }>();
const KEEP = 64;
const KEEP_CHARS = 64 * 1024 * 1024;

function trim() {
  let size = 0;
  for (const entry of loaded.values()) size += entry.size;
  for (const [key, entry] of loaded) {
    if (loaded.size <= KEEP && size <= KEEP_CHARS) return;
    size -= entry.size;
    loaded.delete(key);
  }
}

/** An image file's contents as a data URL. */
export function readImageFile(path: string, directory: string): Promise<string> {
  return invoke<string>("read_file_base64", { path, directory }).then((base64) => `data:${imageMimeType(path)};base64,${base64}`);
}

/** The file, or the transcript's copy when there is none or it cannot be read
 * (drafts are often deleted once shown). */
async function read(image: TurnImage, session: string): Promise<Picture> {
  if (!image.path) return { src: await hubApi.turnImage(session, image) };
  try {
    return { src: await readImageFile(image.path, session) };
  } catch (e) {
    const missing = String(e instanceof Error ? e.message : e);
    try {
      return { src: await hubApi.turnImage(session, image), missing };
    } catch {
      throw new Error(missing);
    }
  }
}

/** A picture the agent showed, read once for each time it showed it. */
export function loadPicture(image: TurnImage, session: string): Promise<Picture> {
  const key = `${session}|${image.call}|${image.index}`;
  const held = loaded.get(key);
  if (held) return held.picture;
  const entry = { picture: read(image, session), size: 0 };
  loaded.set(key, entry);
  entry.picture.then(
    (p) => {
      entry.size = p.src.length;
      trim();
    },
    () => loaded.get(key) === entry && loaded.delete(key),
  );
  return entry.picture;
}
