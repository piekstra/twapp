import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { GalleryItem } from "../components/FilePreview/FilePreviewOverlay";
import type { TurnImage } from "./api";
import { loadPicture, type Picture } from "./pictures";

/** A short name: the last two parts of a path, since files like
 * `espresso/preview.gif` differ only in their folder, or the tool that drew it. */
export function imageName(image: TurnImage): string {
  if (image.path) return image.path.split("/").filter(Boolean).slice(-2).join("/");
  const tool = image.tool.split("__").pop() || "image";
  return `${tool} image`;
}

// Gallery entries always use an image extension, even for unknown tool metadata.
function imageExtension(type: string) {
  switch (type) {
    case "image/jpeg": return "jpeg";
    case "image/webp": return "webp";
    case "image/gif": return "gif";
    case "image/bmp": return "bmp";
    default: return "png";
  }
}

function Tile({ image, session, onOpen }: { image: TurnImage; session: string; onOpen: () => void }) {
  const ref = useRef<HTMLButtonElement>(null);
  const [near, setNear] = useState(false);
  const [picture, setPicture] = useState<Picture | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [small, setSmall] = useState(false);
  // A turn can show dozens of pictures: one loads as it nears the visible
  // part of the row.
  useEffect(() => {
    const tile = ref.current;
    if (!tile || near) return;
    const seen = new IntersectionObserver((entries) => entries.some((e) => e.isIntersecting) && setNear(true), {
      root: tile.parentElement,
      rootMargin: "0px 400px",
    });
    seen.observe(tile);
    return () => seen.disconnect();
  }, [near]);
  // A picture shown again keeps its old one until the new one has loaded.
  useEffect(() => {
    if (!near) return;
    let live = true;
    loadPicture(image, session).then(
      (p) => {
        if (!live) return;
        setPicture(p);
        setFailed(null);
      },
      (e) => {
        if (!live) return;
        setPicture(null);
        setFailed(String(e instanceof Error ? e.message : e));
      },
    );
    return () => {
      live = false;
    };
  }, [near, image.call, image.index, session]);
  const name = imageName(image);
  const trouble = failed ?? (picture?.missing && `${picture.missing}\nThis is the copy the agent saw.`);
  return (
    <button ref={ref} className="image-tile" onClick={onOpen} title={[image.path ?? name, trouble].filter(Boolean).join("\n")}>
      <span className="image-tile-pic">
        {picture && (
          <img
            src={picture.src}
            alt=""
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
  /** The newest image's tool call, which names this set of pictures. */
  latest: string;
  images: TurnImage[];
  /** The session's key, which is its directory. */
  session: string;
  onOpen: (items: GalleryItem[], index: number) => void;
  onClose: () => void;
}

/** The pictures the agent showed in its latest turn that showed any, under the terminal. */
export default function ImageStrip({ latest, images, session, onOpen, onClose }: Props) {
  // The newest picture is the last one: the row stays at its end as pictures
  // arrive, unless it was scrolled back.
  const row = useRef<HTMLDivElement>(null);
  const atEnd = useRef(true);
  useLayoutEffect(() => {
    if (row.current && atEnd.current) row.current.scrollLeft = row.current.scrollWidth;
  }, [latest]);
  const open = (index: number) =>
    onOpen(
      images.map((image) => ({
        name: imageName(image),
        path: image.path ?? `${imageName(image)}.${imageExtension(image.media_type)}`,
        load: () => loadPicture(image, session),
      })),
      index,
    );
  return (
    <section className="image-strip" aria-label="Images from the latest turn">
      <div className="image-strip-head">
        <span className="image-strip-title">Images from the latest turn</span>
        <span className="count">{images.length}</span>
        <button
          className="icon-button small image-strip-close"
          onClick={onClose}
          title="Hide until the agent shows another image"
          aria-label="Hide the images"
        >
          ✕
        </button>
      </div>
      <div
        className="image-strip-row"
        ref={row}
        onScroll={(e) => {
          const { scrollLeft, clientWidth, scrollWidth } = e.currentTarget;
          atEnd.current = scrollLeft + clientWidth >= scrollWidth - 8;
        }}
      >
        {images.map((image, index) => (
          <Tile key={image.path ?? `${image.call}:${image.index}`} image={image} session={session} onOpen={() => open(index)} />
        ))}
      </div>
    </section>
  );
}
