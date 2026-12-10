import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { imageMimeType } from "../utils/file";
import type { GalleryItem } from "../components/FilePreview/FilePreviewOverlay";
import type { TurnImage } from "./api";

/** Loaded pictures by turn and file, so switching sessions does not read
 * them again; the oldest go once there are more than `KEEP`. */
const loaded = new Map<string, Promise<string>>();
const KEEP = 48;

/** A picture's `src`: the file, or the bytes that came with it. A file is read
 * once per turn; with no turn (`null`) it is read every time, as it may have changed. */
export function imageSource(image: TurnImage, turn: string | null, directory: string): Promise<string> {
  if (!image.path) return Promise.resolve(`data:${image.media_type};base64,${image.data ?? ""}`);
  const path = image.path;
  const read = () =>
    invoke<string>("read_file_base64", { path, directory }).then((base64) => `data:${imageMimeType(path)};base64,${base64}`);
  if (turn === null) return read();
  const cacheKey = `${directory}|${turn}|${path}`;
  let source = loaded.get(cacheKey);
  if (!source) {
    source = read();
    source.catch(() => loaded.delete(cacheKey));
    loaded.set(cacheKey, source);
    while (loaded.size > KEEP) loaded.delete(loaded.keys().next().value as string);
  }
  return source;
}

/** A short name: the last two parts of a path, since files like
 * `espresso/preview.gif` differ only in their folder, or the tool that drew it. */
export function imageName(image: TurnImage): string {
  if (image.path) return image.path.split("/").filter(Boolean).slice(-2).join("/");
  const tool = image.tool.split("__").pop() || "image";
  return `${tool} image`;
}

function Tile({ image, turn, directory, onOpen }: { image: TurnImage; turn: string; directory: string; onOpen: () => void }) {
  const [src, setSrc] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [small, setSmall] = useState(false);
  useEffect(() => {
    let live = true;
    setSrc(null);
    setFailed(null);
    imageSource(image, turn, directory).then(
      (s) => live && setSrc(s),
      (e) => live && setFailed(String(e)),
    );
    return () => {
      live = false;
    };
  }, [image, turn, directory]);
  const name = imageName(image);
  return (
    <button className="image-tile" onClick={onOpen} title={failed ? `${image.path}: ${failed}` : (image.path ?? name)}>
      <span className="image-tile-pic">
        {src && (
          <img
            src={src}
            alt={name}
            draggable={false}
            className={small ? "pixel" : undefined}
            onLoad={(e) => setSmall(e.currentTarget.naturalWidth > 0 && e.currentTarget.naturalWidth <= 128)}
          />
        )}
        {failed && <span className="image-tile-missing">Not found</span>}
      </span>
      <span className="image-tile-name">{name}</span>
    </button>
  );
}

interface Props {
  turn: string;
  images: TurnImage[];
  /** The session directory, which relative paths are read from. */
  directory: string;
  onOpen: (items: GalleryItem[], index: number) => void;
  onClose: () => void;
}

/** The pictures the agent showed in its latest turn that showed any, under the terminal. */
export default function ImageStrip({ turn, images, directory, onOpen, onClose }: Props) {
  const open = async (index: number) => {
    const items = await Promise.all(
      images.map(async (image): Promise<GalleryItem> => {
        const name = imageName(image);
        if (image.path) return { name, path: image.path };
        return { name: `${name}.${image.media_type.split("/")[1] ?? "png"}`, src: await imageSource(image, turn, directory) };
      }),
    );
    onOpen(items, index);
  };
  return (
    <section className="image-strip" aria-label="Images from the latest turn">
      <div className="image-strip-head">
        <span className="image-strip-title">Images from the latest turn</span>
        <span className="count">{images.length}</span>
        <button
          className="icon-button small image-strip-close"
          onClick={onClose}
          title="Hide until a later turn shows images"
          aria-label="Hide the images"
        >
          ✕
        </button>
      </div>
      <div className="image-strip-row">
        {images.map((image, index) => (
          <Tile
            key={`${turn}:${image.path ?? index}`}
            image={image}
            turn={turn}
            directory={directory}
            onOpen={() => open(index)}
          />
        ))}
      </div>
    </section>
  );
}
