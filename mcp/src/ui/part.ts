// The part on the plate, drawn as on the printer's own page. The card loads
// this by itself, because three.js weighs more than all the rest.
import { decodeToolpath, LayerStage, reached, type Toolpath } from "../../../ui/src/editor/layers3d";

/** The travel moves leave nothing behind. */
const TRAVEL: ReadonlySet<number> = new Set([0]);

class PartStage extends LayerStage {
  constructor(host: HTMLElement) {
    super(host, true);
    // The wheel and an upward swipe belong to the chat around the card.
    this.orbit.enableZoom = this.orbit.enablePan = false;
    this.orbit.domElement!.style.touchAction = "pan-y";
  }
}

export type PartView = {
  /** Turns with the finger or the mouse. built: 0 to 1, or null when nothing is left to come. */
  update(built: number | null, colors: string[]): void;
  dispose(): void;
};

/** Draws the moves at `url` in `host`. Fails without WebGL, without moves or without an answer. */
export async function drawPart(host: HTMLElement, url: string): Promise<PartView> {
  const answer = await fetch(url);
  if (!answer.ok) throw new Error(`No moves: ${answer.status}`);
  const path: Toolpath = decodeToolpath(await answer.arrayBuffer());
  if (!path.moves) throw new Error("No moves");
  const stage = new PartStage(host);
  stage.show(path);
  return {
    update: (built, filamentColors) =>
      stage.update({
        coloring: "filament",
        featureColors: [],
        filamentColors,
        hidden: TRAVEL,
        from: 0,
        to: built === null ? path.moves : reached(path, built),
        ghost: built !== null,
      }),
    dispose: () => stage.dispose(),
  };
}
