// The scenes of the trailer. Lengths are whole bars at 120 beats a minute (2 s), so that pictures and music fit together.
export const SCENES = [["intro", 12], ["away", 16], ["board", 16], ["layers", 12], ["setup", 16], ["dash", 20], ["apps", 20], ["voice", 16], ["sync", 8], ["ai", 16], ["storage", 16], ["gates", 16], ["update", 16], ["panel", 8], ["machines", 12], ["end", 12]];
let at = 0;
export const S = Object.fromEntries(SCENES.map(([id, T]) => { const s = { id, T, from: at }; at += T; return [id, s]; }));
export const LENGTH = at;
