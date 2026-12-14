/**
 * Client-side layout for the design board (C13).
 *
 * `@dagrejs/dagre` (the smallest of the candidates) lays out the main blocks in
 * a top-to-bottom flow. Rank order is pinned by the blocks' `order` hint via a
 * chain of invisible edges, so the same board always produces the same ranks
 * and a block that only gains notes does not move anything else.
 *
 * `detail` blocks are placed beside their parent and joined by a dotted line;
 * groups become frames around their members. No position is ever sent over the
 * wire.
 */

import dagre from "@dagrejs/dagre";

import type { Board, BoardBlock, BoardLink } from "../state/board";

/** A card's fixed size. Fixed sizes keep the layout stable as text changes. */
export const BLOCK_WIDTH = 196;
export const BLOCK_HEIGHT = 104;
/** Detail cards are a little taller because they carry a diagram. */
export const DETAIL_WIDTH = 248;
export const DETAIL_HEIGHT = 220;
/** Horizontal gap between a detail card and its parent. */
const DETAIL_GAP = 56;
const DETAIL_STACK = 12;
const MARGIN = 20;

export interface PlacedBlock {
  block: BoardBlock;
  x: number;
  y: number;
  width: number;
  height: number;
  detail: boolean;
}

export interface BoardFrame {
  id: string;
  title: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface BoardGeometry {
  blocks: PlacedBlock[];
  frames: BoardFrame[];
  width: number;
  height: number;
}

/** A line from `from` to `to` with an optional label anchor. */
export interface LinkPath {
  id: string;
  label: string;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  /** Where the label sits. */
  cx: number;
  cy: number;
  /** A dotted connector (parent → detail). */
  dotted: boolean;
}

/** The blocks that take part in the main dagre flow (everything but details). */
function mainBlocks(board: Board): BoardBlock[] {
  return board.blocks
    .filter((block) => block.kind !== "detail" || !block.parent)
    .slice()
    .sort((left, right) => left.order - right.order || left.id.localeCompare(right.id));
}

/** Detail blocks whose parent exists on this board. */
function detailBlocks(board: Board): BoardBlock[] {
  const ids = new Set(board.blocks.map((block) => block.id));
  return board.blocks.filter(
    (block) =>
      block.kind === "detail" &&
      Boolean(block.parent) &&
      ids.has(block.parent as string),
  );
}

/**
 * The rank (row) each main block lands in: its `order`, so a stable board keeps
 * its rows. Exported so the stability rule is unit tested directly.
 */
export function blockRanks(board: Board): Map<string, number> {
  const ranks = new Map<string, number>();
  const ordered = mainBlocks(board);
  ordered.forEach((block, index) => {
    ranks.set(block.id, index === 0 ? 0 : block.order);
  });
  return ranks;
}

/** Lay out one board. Deterministic: the same board yields the same geometry. */
export function layoutBoard(board: Board): BoardGeometry {
  const main = mainBlocks(board);
  if (!main.length && !board.blocks.length) {
    return { blocks: [], frames: [], width: 0, height: 0 };
  }

  const graph = new dagre.graphlib.Graph({ multigraph: true });
  graph.setGraph({
    rankdir: "TB",
    nodesep: 30,
    ranksep: 54,
    marginx: MARGIN,
    marginy: MARGIN,
    ranker: "longest-path",
  });
  graph.setDefaultEdgeLabel(() => ({}));

  // Insert in `order` order so dagre's within-rank ordering is stable.
  main.forEach((block) => {
    graph.setNode(block.id, { width: BLOCK_WIDTH, height: BLOCK_HEIGHT });
  });
  // The chain pins the rank of each block to its creation order; the real
  // links are non-constraint so they never add ranks of their own.
  for (let index = 1; index < main.length; index += 1) {
    graph.setEdge(main[index - 1].id, main[index].id, { minlen: 1, weight: 100 }, "order");
  }
  for (const link of board.links) {
    if (graph.hasNode(link.from) && graph.hasNode(link.to) && link.from !== link.to) {
      graph.setEdge(link.from, link.to, { constraint: false }, `link-${link.id}`);
    }
  }
  dagre.layout(graph);

  const placed: PlacedBlock[] = [];
  let maxBottom = 0;
  for (const block of main) {
    const node = graph.node(block.id) as { x: number; y: number } | undefined;
    const x = (node?.x ?? MARGIN + BLOCK_WIDTH / 2) - BLOCK_WIDTH / 2;
    const y = (node?.y ?? MARGIN + BLOCK_HEIGHT / 2) - BLOCK_HEIGHT / 2;
    placed.push({
      block,
      x,
      y,
      width: BLOCK_WIDTH,
      height: BLOCK_HEIGHT,
      detail: false,
    });
    maxBottom = Math.max(maxBottom, y + BLOCK_HEIGHT);
  }

  // Details go in a column beside the main flow, aligned with their parent;
  // their own column means they never move or overlap the main cards.
  const byId = new Map(placed.map((entry) => [entry.block.id, entry]));
  const detailCount = new Map<string, number>();
  const mainRight = placed.reduce((right, entry) => Math.max(right, entry.x + entry.width), 0);
  const detailX = mainRight + DETAIL_GAP;
  const occupiedDetails: { top: number; bottom: number }[] = [];
  for (const block of detailBlocks(board)) {
    const parent = byId.get(block.parent as string);
    if (!parent) continue;
    const index = detailCount.get(parent.block.id) ?? 0;
    detailCount.set(parent.block.id, index + 1);
    let y = parent.y + index * (DETAIL_HEIGHT + DETAIL_STACK);
    // Nudge down past an earlier parent's detail rather than overlap it.
    for (const gap of occupiedDetails) {
      if (y < gap.bottom + DETAIL_STACK && y + DETAIL_HEIGHT > gap.top) {
        y = gap.bottom + DETAIL_STACK;
      }
    }
    occupiedDetails.push({ top: y, bottom: y + DETAIL_HEIGHT });
    placed.push({
      block,
      x: detailX,
      y,
      width: DETAIL_WIDTH,
      height: DETAIL_HEIGHT,
      detail: true,
    });
    maxBottom = Math.max(maxBottom, y + DETAIL_HEIGHT);
  }
  const maxRight = Math.max(mainRight, detailX + DETAIL_WIDTH);

  const frames = groupFrames(board, placed);
  // A frame can extend past the cards it wraps.
  const frameRight = frames.reduce((right, frame) => Math.max(right, frame.x + frame.width), 0);
  const frameBottom = frames.reduce((bottom, frame) => Math.max(bottom, frame.y + frame.height), 0);

  return {
    blocks: placed,
    frames,
    width: Math.max(maxRight, frameRight) + MARGIN,
    height: Math.max(maxBottom, frameBottom) + MARGIN,
  };
}

/** Frame boxes around each group's main blocks. */
function groupFrames(board: Board, placed: PlacedBlock[]): BoardFrame[] {
  const frames: BoardFrame[] = [];
  for (const group of board.groups) {
    const members = placed.filter(
      (entry) => !entry.detail && entry.block.group === group.id,
    );
    if (!members.length) continue;
    const left = Math.min(...members.map((entry) => entry.x));
    const top = Math.min(...members.map((entry) => entry.y));
    const right = Math.max(...members.map((entry) => entry.x + entry.width));
    const bottom = Math.max(...members.map((entry) => entry.y + entry.height));
    frames.push({
      id: group.id,
      title: group.title,
      x: left - 14,
      y: top - 30,
      width: right - left + 28,
      height: bottom - top + 44,
    });
  }
  return frames;
}

/** Anchor points for every link, plus the dotted parent→detail connectors. */
export function linkPaths(board: Board, geometry: BoardGeometry): LinkPath[] {
  const placed = new Map(geometry.blocks.map((entry) => [entry.block.id, entry]));
  const paths: LinkPath[] = [];
  for (const link of board.links) {
    const from = placed.get(link.from);
    const to = placed.get(link.to);
    if (!from || !to || from === to) continue;
    paths.push(anchor(link, from, to, false));
  }
  for (const entry of geometry.blocks) {
    if (!entry.detail || !entry.block.parent) continue;
    const parent = placed.get(entry.block.parent);
    if (!parent) continue;
    const synthetic: BoardLink = {
      id: `detail-${entry.block.id}`,
      from: parent.block.id,
      to: entry.block.id,
      label: "",
    };
    paths.push(anchor(synthetic, parent, entry, true));
  }
  return paths;
}

function anchor(
  link: BoardLink,
  from: PlacedBlock,
  to: PlacedBlock,
  dotted: boolean,
): LinkPath {
  const fromCenterX = from.x + from.width / 2;
  const toCenterX = to.x + to.width / 2;
  // Downward flow: bottom → top. Otherwise (a detail, or a same-row link)
  // side → side.
  let x1: number;
  let y1: number;
  let x2: number;
  let y2: number;
  if (to.y > from.y + from.height) {
    x1 = fromCenterX;
    y1 = from.y + from.height;
    x2 = toCenterX;
    y2 = to.y;
  } else if (to.x > from.x) {
    x1 = from.x + from.width;
    y1 = from.y + from.height / 2;
    x2 = to.x;
    y2 = to.y + to.height / 2;
  } else {
    x1 = from.x;
    y1 = from.y + from.height / 2;
    x2 = to.x + to.width;
    y2 = to.y + to.height / 2;
  }
  return {
    id: link.id,
    label: link.label,
    x1,
    y1,
    x2,
    y2,
    cx: (x1 + x2) / 2,
    cy: (y1 + y2) / 2,
    dotted,
  };
}
