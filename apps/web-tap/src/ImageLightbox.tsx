import { useRef } from "react";
import { createPortal } from "react-dom";
import { X } from "lucide-react";
import { useOverlay } from "./overlay";
import { overlayHost } from "./viewport";
import type { Translate } from "./i18n";

export type LightboxImage = {
  src: string;
  alt: string;
  fileName?: string;
};

/**
 * Accessible Tap-style image lightbox: fixed scrim, centered image, caption and close controls.
 * Uses Tap's overlay stack rather than `<dialog>.showModal()` or `inert`.
 */
export function ImageLightbox({ image, onClose, t }: {
  image: LightboxImage | null;
  onClose: () => void;
  t: Translate;
}) {
  const box = useRef<HTMLDivElement>(null);
  useOverlay(box, Boolean(image), onClose);
  if (!image) return null;
  const caption = image.fileName || image.alt || t("imageAttachment");
  const content = <>
    <div className="tap-lightbox-scrim" onClick={onClose} aria-hidden />
    <div ref={box} className="tap-lightbox" role="dialog" aria-modal="true" aria-label={caption} tabIndex={-1}
      onClick={(event) => { if (event.target === event.currentTarget) onClose(); }}>
      <figure className="tap-lightbox-card">
        <div className="tap-lightbox-head">
          <figcaption className="tap-lightbox-caption" title={caption}>{caption}</figcaption>
          <button type="button" className="tap-lightbox-close" data-autofocus aria-label={t("close")} title={t("close")}
            onClick={onClose}>
            <X size={18} />
          </button>
        </div>
        <img className="tap-lightbox-img" src={image.src} alt={image.alt} />
      </figure>
    </div>
  </>;
  return typeof document !== "undefined" && typeof document.createElement === "function"
    ? createPortal(content, overlayHost())
    : content;
}
