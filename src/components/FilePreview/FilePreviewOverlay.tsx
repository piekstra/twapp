import { forwardRef, useEffect, useImperativeHandle, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import yaml from "js-yaml";
import { isYamlFile, isHtmlFile, isImageFile, isPdfFile, isMediaFile, imageMimeType, mediaMimeType } from "../../utils/file";
import { remarkAutolinkFilePaths } from "../../utils/markdown";
import { markdownComponents as buildMarkdownComponents } from "../markdown";
import { renderJsonNode, renderYamlNode } from "./renderers";
import { PLAIN_INPUT } from "../../utils/plainInput";

/** One picture of a gallery. `path` is its file, or a file name for one with no
 * file. `missing` says why the file could not be read, when what loads is the
 * copy the agent saw. */
export interface GalleryItem {
  name: string;
  path: string;
  load: () => Promise<{ src: string; missing?: string }>;
}

const CANNOT_PLAY = "This window cannot play the file. Open in player tries the Mac's own.";

export interface FilePreviewHandle {
  open: (path: string, directory?: string | null) => void;
  /** Show `items[index]`, with ← and → stepping through the rest. */
  openGallery: (items: GalleryItem[], index: number) => void;
}

/** Overlay that previews a file the user ⌘-clicked in a terminal or note. */
const FilePreviewOverlay = forwardRef<FilePreviewHandle>(function FilePreviewOverlay(_props, ref) {
  const [previewFile, setPreviewFile] = useState<{ path: string; content: string; note?: string } | null>(null);
  const [previewDirectory, setPreviewDirectory] = useState<string | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [jsonRawView, setJsonRawView] = useState(false);
  const [htmlRawView, setHtmlRawView] = useState(false);
  const [jsonCollapsed, setJsonCollapsed] = useState<Set<string>>(new Set());
  const [previewSearchOpen, setPreviewSearchOpen] = useState(false);
  const [previewSearchQuery, setPreviewSearchQuery] = useState("");
  const [previewSearchIndex, setPreviewSearchIndex] = useState(0);
  const [previewSearchCount, setPreviewSearchCount] = useState(0);
  const previewSearchInputRef = useRef<HTMLInputElement>(null);
  const previewContentRef = useRef<HTMLDivElement>(null);
  const [imageZoom, setImageZoom] = useState(1);
  const [imagePan, setImagePan] = useState({ x: 0, y: 0 });
  const imageDragging = useRef(false);
  const imageDragStart = useRef({ x: 0, y: 0 });
  const imagePanStart = useRef({ x: 0, y: 0 });
  const imageContainerRef = useRef<HTMLDivElement>(null);
  const [gallery, setGallery] = useState<{ items: GalleryItem[]; index: number } | null>(null);
  // Each file shown or closed takes a number; a read that finishes after a
  // later one began is dropped, so it neither shows the wrong picture nor
  // opens the preview again after it was closed.
  const request = useRef(0);
  // Pixel art drawn a few pixels wide stays sharp when it is scaled up.
  const [pixelated, setPixelated] = useState(false);
  /** Why a video or sound does not play here, or in the Mac's player. */
  const [mediaError, setMediaError] = useState<string | null>(null);

  /** Start showing another file; the result tells whether it is still the one asked for. */
  const begin = () => {
    const asked = ++request.current;
    setPreviewLoading(true);
    setPreviewError(null);
    setJsonRawView(false);
    setHtmlRawView(false);
    setJsonCollapsed(new Set());
    setPreviewSearchOpen(false);
    setPreviewSearchQuery("");
    setPreviewSearchCount(0);
    setPreviewSearchIndex(0);
    setImageZoom(1);
    setImagePan({ x: 0, y: 0 });
    setPixelated(false);
    setMediaError(null);
    return () => asked === request.current;
  };

  const handleFilePreview = async (filePath: string, directory: string | null = previewDirectory) => {
    const current = begin();
    setPreviewDirectory(directory);
    try {
      if (isImageFile(filePath)) {
        const base64 = await invoke<string>("read_file_base64", { path: filePath, directory });
        if (!current()) return;
        setPreviewFile({ path: filePath, content: `data:${imageMimeType(filePath)};base64,${base64}` });
      } else if (isPdfFile(filePath)) {
        const base64 = await invoke<string>("read_file_base64", { path: filePath, directory });
        if (!current()) return;
        const bytes = Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
        const url = URL.createObjectURL(new Blob([bytes], { type: "application/pdf" }));
        setPreviewFile({ path: filePath, content: url });
      } else if (isMediaFile(filePath)) {
        const bytes = await invoke<ArrayBuffer>("read_media", { path: filePath, directory });
        if (!current()) return;
        const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: mediaMimeType(filePath) }));
        setPreviewFile({ path: filePath, content: url });
      } else {
        const content = await invoke<string>("read_file", { path: filePath, directory });
        if (!current()) return;
        setPreviewFile({ path: filePath, content });
      }
    } catch (e) {
      if (!current()) return;
      setPreviewError(e instanceof Error ? e.message : String(e));
      setPreviewFile({ path: filePath, content: "" });
    } finally {
      if (current()) setPreviewLoading(false);
    }
  };

  const showGalleryItem = async (items: GalleryItem[], index: number) => {
    const { path, load } = items[index];
    const current = begin();
    setGallery({ items, index });
    try {
      const { src, missing } = await load();
      if (!current()) return;
      setPreviewFile({ path, content: src, note: missing && `${missing}. This is the copy the agent saw.` });
    } catch (e) {
      if (!current()) return;
      setPreviewError(e instanceof Error ? e.message : String(e));
      setPreviewFile({ path, content: "" });
    } finally {
      if (current()) setPreviewLoading(false);
    }
  };

  const stepGallery = (delta: number) => {
    if (!gallery || gallery.items.length < 2) return;
    const count = gallery.items.length;
    showGalleryItem(gallery.items, (gallery.index + delta + count) % count);
  };

  const close = () => {
    request.current += 1;
    setPreviewLoading(false);
    setPreviewFile(null);
    setPreviewError(null);
    setPreviewSearchOpen(false);
    setPreviewSearchQuery("");
    setGallery(null);
  };

  useImperativeHandle(ref, () => ({
    open: (path: string, directory?: string | null) => {
      setGallery(null);
      handleFilePreview(path, directory ?? null);
    },
    openGallery: (items: GalleryItem[], index: number) => {
      if (items.length === 0) return;
      showGalleryItem(items, Math.max(0, Math.min(index, items.length - 1)));
    },
  }));

  // A PDF, video or sound shows from an object URL, released once another file replaces it or the preview closes.
  useEffect(() => {
    const url = previewFile && (isPdfFile(previewFile.path) || isMediaFile(previewFile.path)) ? previewFile.content : "";
    if (!url) return;
    return () => URL.revokeObjectURL(url);
  }, [previewFile]);

  const markdownComponents = buildMarkdownComponents((path) => handleFilePreview(path));

  const parsedJson = useMemo(() => {
    if (!previewFile?.path.endsWith(".json")) return null;
    try {
      return JSON.parse(previewFile.content);
    } catch {
      return null;
    }
  }, [previewFile]);

  const parsedYaml = useMemo(() => {
    if (!previewFile || !isYamlFile(previewFile.path)) return null;
    try {
      return yaml.load(previewFile.content);
    } catch {
      return null;
    }
  }, [previewFile]);

  const toggleJsonCollapse = (path: string) => {
    setJsonCollapsed((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  };

  // File preview keyboard shortcuts (Escape, Cmd+F)
  useEffect(() => {
    // A gallery takes ← → and Escape while its first picture still loads.
    if (!previewFile && !gallery) return;
    const handler = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (previewSearchOpen) {
          setPreviewSearchOpen(false);
          setPreviewSearchQuery("");
          setPreviewSearchCount(0);
        } else {
          close();
        }
      }
      if (gallery && !previewSearchOpen && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
        e.preventDefault();
        e.stopPropagation();
        stepGallery(e.key === "ArrowRight" ? 1 : -1);
      }
      if ((e.metaKey || e.ctrlKey) && e.key === "f") {
        const path = previewFile?.path || "";
        if (path.endsWith(".md") || path.endsWith(".json") || isYamlFile(path)) {
          e.preventDefault();
          e.stopPropagation();
          setPreviewSearchOpen(true);
          setTimeout(() => previewSearchInputRef.current?.focus(), 0);
        }
      }
    };
    document.addEventListener("keydown", handler);
    return () => document.removeEventListener("keydown", handler);
  }, [previewFile, previewSearchOpen, gallery]);

  // Image preview wheel-to-zoom (non-passive for preventDefault)
  useEffect(() => {
    const el = imageContainerRef.current;
    if (!el) return;
    const handler = (e: WheelEvent) => {
      e.preventDefault();
      const delta = e.deltaY > 0 ? -0.1 : 0.1;
      setImageZoom((z) => Math.min(10, Math.max(0.1, Math.round((z + delta) * 10) / 10)));
    };
    el.addEventListener("wheel", handler, { passive: false });
    return () => el.removeEventListener("wheel", handler);
  });

  // Search highlighting in file preview
  const searchMarksRef = useRef<HTMLElement[]>([]);
  useEffect(() => {
    const container = previewContentRef.current;
    if (!container) return;

    // Clear previous highlights
    container.querySelectorAll("mark.search-highlight").forEach((mark) => {
      const parent = mark.parentNode;
      if (parent) {
        parent.replaceChild(document.createTextNode(mark.textContent || ""), mark);
        parent.normalize();
      }
    });
    searchMarksRef.current = [];

    if (!previewSearchOpen || !previewSearchQuery) {
      setPreviewSearchCount(0);
      return;
    }

    const query = previewSearchQuery.toLowerCase();
    const marks: HTMLElement[] = [];
    const walker = document.createTreeWalker(container, NodeFilter.SHOW_TEXT);
    const textNodes: Text[] = [];
    while (walker.nextNode()) textNodes.push(walker.currentNode as Text);

    for (const textNode of textNodes) {
      const text = textNode.textContent || "";
      const lower = text.toLowerCase();
      let idx = lower.indexOf(query);
      if (idx === -1) continue;

      const frag = document.createDocumentFragment();
      let lastIdx = 0;
      while (idx !== -1) {
        if (idx > lastIdx) frag.appendChild(document.createTextNode(text.slice(lastIdx, idx)));
        const mark = document.createElement("mark");
        mark.className = "search-highlight";
        mark.textContent = text.slice(idx, idx + query.length);
        frag.appendChild(mark);
        marks.push(mark);
        lastIdx = idx + query.length;
        idx = lower.indexOf(query, lastIdx);
      }
      if (lastIdx < text.length) frag.appendChild(document.createTextNode(text.slice(lastIdx)));
      textNode.parentNode?.replaceChild(frag, textNode);
    }

    searchMarksRef.current = marks;
    setPreviewSearchCount(marks.length);
    const clampedIdx = Math.min(previewSearchIndex, Math.max(0, marks.length - 1));
    if (clampedIdx !== previewSearchIndex) setPreviewSearchIndex(clampedIdx);
    if (marks[clampedIdx]) {
      marks.forEach((m) => m.classList.remove("search-highlight-active"));
      marks[clampedIdx].classList.add("search-highlight-active");
      marks[clampedIdx].scrollIntoView({ block: "center", behavior: "smooth" });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [previewSearchQuery, previewSearchOpen, previewFile, jsonRawView, jsonCollapsed]);

  const navigateSearch = (direction: 1 | -1) => {
    const marks = searchMarksRef.current;
    if (marks.length === 0) return;
    const newIndex = (previewSearchIndex + direction + marks.length) % marks.length;
    setPreviewSearchIndex(newIndex);
    marks.forEach((m) => m.classList.remove("search-highlight-active"));
    if (marks[newIndex]) {
      marks[newIndex].classList.add("search-highlight-active");
      marks[newIndex].scrollIntoView({ block: "center", behavior: "smooth" });
    }
  };

  if (!previewFile && !previewLoading) return null;

  return (
      <div className="file-preview-overlay" onClick={close}>
        <div
          className={`file-preview-panel${previewFile && !previewError && isPdfFile(previewFile.path) ? " file-preview-panel-tall" : ""}`}
          onClick={(e) => e.stopPropagation()}
        >
          <div className="file-preview-header">
            <span className="file-preview-path">{gallery?.items[gallery.index]?.path ?? previewFile?.path ?? ""}</span>
            <div className="file-preview-header-actions">
              {gallery && gallery.items.length > 1 && (
                <div className="file-preview-gallery-nav">
                  <button className="file-preview-toggle" onClick={() => stepGallery(-1)} title="Previous image (←)" aria-label="Previous image">
                    ←
                  </button>
                  <span className="file-preview-gallery-count" role="status">
                    {gallery.index + 1} of {gallery.items.length}
                    <span className="sr-only">: {gallery.items[gallery.index]?.name}</span>
                  </span>
                  <button className="file-preview-toggle" onClick={() => stepGallery(1)} title="Next image (→)" aria-label="Next image">
                    →
                  </button>
                </div>
              )}
              {previewFile?.path.endsWith(".json") && parsedJson !== null && (
                <button
                  className="file-preview-toggle"
                  onClick={() => setJsonRawView(!jsonRawView)}
                >
                  {jsonRawView ? "Tree" : "Raw"}
                </button>
              )}
              {previewFile && isYamlFile(previewFile.path) && parsedYaml !== null && (
                <button
                  className="file-preview-toggle"
                  onClick={() => setJsonRawView(!jsonRawView)}
                >
                  {jsonRawView ? "Tree" : "Raw"}
                </button>
              )}
              {previewFile && isMediaFile(previewFile.path) && (
                <button
                  className="file-preview-toggle"
                  onClick={(e) => {
                    e.currentTarget.closest(".file-preview-panel")?.querySelector<HTMLMediaElement>("video, audio")?.pause();
                    invoke("open_media", { path: previewFile.path, directory: previewDirectory }).catch((error) => setMediaError(String(error)));
                  }}
                  title="Open it in the Mac's default player"
                >
                  Open in player
                </button>
              )}
              {previewFile && isHtmlFile(previewFile.path) && (
                <button
                  className="file-preview-toggle"
                  onClick={() => setHtmlRawView(!htmlRawView)}
                >
                  {htmlRawView ? "Rendered" : "Source"}
                </button>
              )}
              {previewFile && (previewFile.path.endsWith(".md") || previewFile.path.endsWith(".json") || isYamlFile(previewFile.path)) && (
                <button
                  className="file-preview-search-btn"
                  onClick={() => {
                    setPreviewSearchOpen(!previewSearchOpen);
                    if (!previewSearchOpen) setTimeout(() => previewSearchInputRef.current?.focus(), 0);
                  }}
                >
                  Find
                </button>
              )}
              <button
                className="file-preview-close"
                onClick={close}
              >
                x
              </button>
            </div>
          </div>
          {previewSearchOpen && (
            <div className="file-preview-search-bar">
              <input
                ref={previewSearchInputRef}
                className="file-preview-search-input"
                {...PLAIN_INPUT}
                placeholder="Search..."
                value={previewSearchQuery}
                onChange={(e) => { setPreviewSearchQuery(e.target.value); setPreviewSearchIndex(0); }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && e.shiftKey) { e.preventDefault(); navigateSearch(-1); }
                  else if (e.key === "Enter") { e.preventDefault(); navigateSearch(1); }
                  else if (e.key === "Escape") { setPreviewSearchOpen(false); setPreviewSearchQuery(""); }
                }}
              />
              <span className="file-preview-search-count">
                {previewSearchQuery
                  ? previewSearchCount > 0
                    ? `${previewSearchIndex + 1} of ${previewSearchCount}`
                    : "No matches"
                  : ""}
              </span>
              <button className="file-preview-search-nav" onClick={() => navigateSearch(-1)}>&uarr;</button>
              <button className="file-preview-search-nav" onClick={() => navigateSearch(1)}>&darr;</button>
            </div>
          )}
          {mediaError && <div className="file-preview-note" role="alert">{mediaError}</div>}
          {previewFile?.note && !previewLoading && <div className="file-preview-note">{previewFile.note}</div>}
          <div className="file-preview-content" ref={previewContentRef}>
            {previewLoading ? (
              <div className="file-preview-loading">Loading...</div>
            ) : previewError ? (
              <div className="file-preview-error">{previewError}</div>
            ) : previewFile?.path.endsWith(".md") ? (
              <div className="file-preview-markdown">
                <Markdown remarkPlugins={[remarkGfm, remarkAutolinkFilePaths]} components={markdownComponents}>{previewFile.content}</Markdown>
              </div>
            ) : previewFile?.path.endsWith(".json") && parsedJson !== null ? (
              <div className="file-preview-json">
                {jsonRawView ? (
                  <pre className="file-preview-code">{JSON.stringify(parsedJson, null, 2)}</pre>
                ) : (
                  <div className="json-tree">{renderJsonNode(parsedJson, "$", 0, jsonCollapsed, toggleJsonCollapse)}</div>
                )}
              </div>
            ) : previewFile && isYamlFile(previewFile.path) && parsedYaml !== null ? (
              <div className="file-preview-json">
                {jsonRawView ? (
                  <pre className="file-preview-code">{previewFile.content}</pre>
                ) : (
                  <div className="json-tree">{renderYamlNode(parsedYaml, "$", 0, jsonCollapsed, toggleJsonCollapse)}</div>
                )}
              </div>
            ) : previewFile && isHtmlFile(previewFile.path) ? (
              <div className="file-preview-html">
                {htmlRawView ? (
                  <pre className="file-preview-code">{previewFile.content}</pre>
                ) : (
                  <iframe
                    srcDoc={previewFile.content}
                    sandbox="allow-same-origin"
                    className="file-preview-html-iframe"
                    title="HTML Preview"
                  />
                )}
              </div>
            ) : previewFile && isPdfFile(previewFile.path) ? (
              // Not sandboxed: WebKit shows nothing for a PDF in a sandboxed frame.
              <iframe src={previewFile.content} className="file-preview-pdf" title="PDF Preview" />
            ) : previewFile && isMediaFile(previewFile.path) ? (
              mediaMimeType(previewFile.path)!.startsWith("audio/") ? (
                <audio className="file-preview-audio" src={previewFile.content} controls autoPlay onError={() => setMediaError(CANNOT_PLAY)} />
              ) : (
                <video className="file-preview-video" src={previewFile.content} controls autoPlay playsInline onError={() => setMediaError(CANNOT_PLAY)} />
              )
            ) : previewFile && (gallery || isImageFile(previewFile.path)) ? (
              <div
                className="file-preview-image"
                ref={imageContainerRef}
                onMouseDown={(e) => {
                  if (imageZoom > 1 && e.button === 0) {
                    imageDragging.current = true;
                    imageDragStart.current = { x: e.clientX, y: e.clientY };
                    imagePanStart.current = { ...imagePan };
                    e.preventDefault();
                  }
                }}
                onMouseMove={(e) => {
                  if (imageDragging.current) {
                    setImagePan({
                      x: imagePanStart.current.x + e.clientX - imageDragStart.current.x,
                      y: imagePanStart.current.y + e.clientY - imageDragStart.current.y,
                    });
                  }
                }}
                onMouseUp={() => { imageDragging.current = false; }}
                onMouseLeave={() => { imageDragging.current = false; }}
                style={{ cursor: imageZoom > 1 ? (imageDragging.current ? "grabbing" : "grab") : "default" }}
              >
                <img
                  src={previewFile.content}
                  alt={previewFile.path.split("/").pop() || "preview"}
                  draggable={false}
                  onLoad={(e) => setPixelated(e.currentTarget.naturalWidth > 0 && e.currentTarget.naturalWidth <= 256)}
                  className={pixelated ? "pixel" : undefined}
                  style={{
                    transform: `scale(${imageZoom}) translate(${imagePan.x / imageZoom}px, ${imagePan.y / imageZoom}px)`,
                  }}
                />
                <div className="image-zoom-controls">
                  <button onClick={() => { setImageZoom(1); setImagePan({ x: 0, y: 0 }); }} title="Fit to view">Fit</button>
                  <button onClick={() => setImageZoom((z) => Math.max(0.1, Math.round((z - 0.25) * 10) / 10))} title="Zoom out">-</button>
                  <span className="image-zoom-level">{Math.round(imageZoom * 100)}%</span>
                  <button onClick={() => setImageZoom((z) => Math.min(10, Math.round((z + 0.25) * 10) / 10))} title="Zoom in">+</button>
                  <button onClick={() => { setImageZoom(1); setImagePan({ x: 0, y: 0 }); }} title="Actual size">1:1</button>
                </div>
              </div>
            ) : (
              <pre className="file-preview-code">{previewFile?.content}</pre>
            )}
          </div>
        </div>
      </div>
  );
});

export default FilePreviewOverlay;
