import { useEffect, useState } from "react";
import { imageSource } from "./ImageStrip";
import type { ImageHover as Hover } from "./terminals";

const GAP = 14;
/** The largest the card gets: a 240px picture and its padding. */
const SIZE = 256;

/** The thumbnail of the image path the pointer rests on in a terminal. */
export default function ImageHover({ hover }: { hover: NonNullable<Hover> }) {
  const [src, setSrc] = useState<string | null>(null);
  const [small, setSmall] = useState(false);
  useEffect(() => {
    let live = true;
    setSrc(null);
    imageSource({ path: hover.path, media_type: "", data: null, tool: "Read" }, null, hover.directory).then(
      (s) => live && setSrc(s),
      () => live && setSrc(null),
    );
    return () => {
      live = false;
    };
  }, [hover.path, hover.directory]);
  if (!src) return null;
  // Below and to the right of the pointer, flipped where the window ends.
  const left = hover.x + GAP + SIZE > window.innerWidth ? hover.x - GAP - SIZE : hover.x + GAP;
  const top = hover.y + GAP + SIZE > window.innerHeight ? hover.y - GAP - SIZE : hover.y + GAP;
  return (
    <div className="image-hover" style={{ left: Math.max(4, left), top: Math.max(4, top) }}>
      <img
        src={src}
        alt={hover.path}
        className={small ? "pixel" : undefined}
        onLoad={(e) => setSmall(e.currentTarget.naturalWidth > 0 && e.currentTarget.naturalWidth <= 128)}
      />
    </div>
  );
}
