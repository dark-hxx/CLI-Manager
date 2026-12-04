import { useEffect, useRef, useState } from "react";

export type MascotMood = "idle" | "working" | "sleeping";
export type MascotVariant = "claude" | "codex" | "gemini" | "kimi" | "cli";

type PixelRect = readonly [x: number, y: number, w: number, h: number, fill: string];

/** Pixel-art sprites on a 24x20 grid whose bottom row rests flush on the card rim. */
const SPRITES: Record<MascotVariant, readonly PixelRect[]> = {
  claude: [
    // Official Claude Code "Clawd" pixel silhouette (terracotta #D97757), perched flush on y=20
    [3, 5, 18, 12, "#d97757"],
    [0, 11, 3, 3, "#d97757"],
    [21, 11, 3, 3, "#d97757"],
    // Four symmetrical perched legs resting flush on rim (y: 17..20)
    [4, 17, 2, 3, "#d97757"],
    [7, 17, 2, 3, "#d97757"],
    [15, 17, 2, 3, "#d97757"],
    [18, 17, 2, 3, "#d97757"],
    // High-contrast charcoal eyes legible on both Warm Paper light and Warm Obsidian dark
    [6, 8, 2, 3, "#1c1410"],
    [16, 8, 2, 3, "#1c1410"],
  ],
  codex: [
    // Upper blossom lobes (soft lavender-periwinkle)
    [6, 3, 4, 1, "#9e95ff"], [14, 3, 4, 1, "#9e95ff"],
    [5, 4, 14, 1, "#9e95ff"],
    [4, 5, 16, 2, "#8b92ff"],
    // Mid blossom body + left/right side lobes (Codex cornflower indigo)
    [3, 7, 18, 1, "#748cff"],
    [2, 8, 20, 5, "#687eff"],
    // Lower blossom body + bottom lobes (Codex royal indigo)
    [3, 13, 18, 1, "#5568ff"],
    [4, 14, 16, 2, "#4b5aff"],
    [5, 16, 6, 1, "#4350f5"], [13, 16, 6, 1, "#4350f5"],
    [6, 17, 4, 1, "#3e48eb"], [14, 17, 4, 1, "#3e48eb"],
    // Perched feet resting flush on rim (y: 18..20)
    [7, 18, 2, 2, "#3941e8"], [15, 18, 2, 2, "#3941e8"],
    // Crisp white >_ terminal prompt centered inside blossom (y: 8..13)
    [6, 8, 2, 1, "#ffffff"],
    [7, 9, 2, 1, "#ffffff"],
    [8, 10, 2, 1, "#ffffff"],
    [7, 11, 2, 1, "#ffffff"],
    [6, 12, 2, 1, "#ffffff"],
    [12, 11, 6, 2, "#ffffff"],
  ],
  gemini: [
    // Spark antennae
    [8, 1, 2, 1, "#fde68a"], [9, 2, 1, 2, "#f59e0b"],
    [14, 1, 2, 1, "#fde68a"], [14, 2, 1, 2, "#f59e0b"],
    // Translucent pixel wings
    [2, 6, 4, 3, "#e0f2fe"], [3, 5, 2, 1, "#93c5fd"],
    [18, 6, 4, 3, "#e0f2fe"], [19, 5, 2, 1, "#93c5fd"],
    // Honey-gold & indigo bee body
    [8, 4, 8, 1, "#312e81"], [5, 7, 1, 8, "#312e81"], [18, 7, 1, 8, "#312e81"],
    [6, 5, 12, 11, "#f59e0b"], [8, 5, 8, 2, "#fde68a"],
    // Eyes + indigo stripes
    [8, 8, 2, 3, "#1e1b4b"], [8, 8, 1, 1, "#ffffff"],
    [14, 8, 2, 3, "#1e1b4b"], [14, 8, 1, 1, "#ffffff"],
    [6, 12, 12, 2, "#312e81"], [7, 15, 10, 1, "#312e81"],
    // Feet
    [8, 17, 2, 3, "#312e81"], [14, 17, 2, 3, "#312e81"],
  ],
  kimi: [
    // Tall bunny ears
    [6, 2, 1, 5, "#065f46"], [7, 2, 2, 5, "#34d399"], [8, 3, 1, 3, "#a7f3d0"],
    [17, 2, 1, 5, "#065f46"], [15, 2, 2, 5, "#34d399"], [15, 3, 1, 3, "#a7f3d0"],
    // Round mint buddy
    [7, 6, 10, 1, "#065f46"], [4, 9, 1, 7, "#065f46"], [19, 9, 1, 7, "#065f46"],
    [5, 7, 14, 10, "#34d399"], [8, 8, 8, 2, "#a7f3d0"],
    // Eyes + rosy cheeks
    [8, 10, 2, 3, "#064e3b"], [8, 10, 1, 1, "#ecfdf5"],
    [14, 10, 2, 3, "#064e3b"], [14, 10, 1, 1, "#ecfdf5"],
    [6, 13, 2, 1, "#fda4af"], [16, 13, 2, 1, "#fda4af"],
    // Paws on rim
    [6, 16, 12, 1, "#065f46"],
    [7, 17, 3, 2, "#34d399"], [14, 17, 3, 2, "#34d399"],
    [7, 19, 3, 1, "#065f46"], [14, 19, 3, 1, "#065f46"],
  ],
  cli: [
    // Antenna + monitor bezel
    [11, 2, 2, 2, "#34d399"], [11, 4, 2, 2, "#334155"],
    [4, 6, 16, 11, "#334155"], [5, 6, 14, 1, "#94a3b8"],
    [6, 8, 12, 7, "#0f172a"],
    // Glowing >_ face
    [8, 10, 1, 1, "#34d399"], [9, 11, 1, 1, "#6ee7b7"], [8, 12, 1, 1, "#34d399"],
    [12, 12, 4, 1, "#34d399"],
    // Stand perched on rim
    [10, 17, 4, 2, "#334155"], [7, 19, 10, 1, "#475569"],
  ],
};

/** Map normalized CLI source identifiers to a distinct pixel companion sprite. */
export function mascotVariant(source?: string | null): MascotVariant {
  const key = (source ?? "").trim().toLowerCase();
  if (key === "claude" || key === "claude-code") return "claude";
  if (key === "codex") return "codex";
  if (key === "gemini" || key === "agy") return "gemini";
  if (key === "kimi") return "kimi";
  return "cli";
}

/** Playful per-agent pixel companion perched above the chat composer/task card. */
export function AgentMascot({ source, mood, label }: {
  source?: string | null;
  mood: MascotMood;
  label?: string;
}) {
  const [booped, setBooped] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  useEffect(() => () => clearTimeout(timer.current), []);

  const variant = mascotVariant(source);
  const pixels = SPRITES[variant];
  const title = label || variant;

  const triggerBoop = () => {
    clearTimeout(timer.current);
    setBooped(true);
    timer.current = setTimeout(() => setBooped(false), 450);
  };

  return <button
    type="button"
    tabIndex={-1}
    className={`tap-mascot is-${variant} is-${mood}${booped ? " is-booped" : ""}`}
    aria-label={title}
    title={title}
    onPointerDown={(event) => event.preventDefault()}
    onClick={triggerBoop}>
    <svg viewBox="0 0 24 20" shapeRendering="crispEdges" aria-hidden>
      {pixels.map(([x, y, w, h, fill], index) => (
        <rect key={index} x={x} y={y} width={w} height={h} fill={fill} />
      ))}
      {mood === "working" && <g className="tap-mascot-sparks">
        <rect x={1} y={2} width={2} height={2} fill="var(--brand)" />
        <rect x={20} y={1} width={2} height={2} fill="var(--brand)" />
        <rect x={22} y={3} width={1} height={1} fill="var(--warning)" />
      </g>}
      {mood === "sleeping" && <g className="tap-mascot-sleep" fill="var(--muted-fg)">
        <rect x={18} y={2} width={3} height={1} />
        <rect x={19} y={3} width={1} height={1} />
        <rect x={18} y={4} width={3} height={1} />
        <rect x={21} y={-1} width={3} height={1} />
        <rect x={22} y={0} width={1} height={1} />
        <rect x={21} y={1} width={3} height={1} />
      </g>}
    </svg>
  </button>;
}
