import { Channel } from "@tauri-apps/api/core";
import { invoke } from "./common";
import type { DragData } from "$lib/state/drag.svelte";

/** Arguments of the native `start_file_drag` command: absolute paths plus the drag preview image path. */
export interface FileDragOptions { item: string[]; icon: string }

/** Completion payload the host sends over the drag result channel (`native_file_drag::Completion`). */
export interface CallbackPayload { result: "Dropped" | "Cancel"; cursorPos: { x: number; y: number }; /** True when GTK's WebKit drag source lacked `text/uri-list` and returned authority to DOM drop (#2020). */ domFallback?: boolean }

/** The host binds the source to native events before either IPC channel runs. */
export function startFileDrag(options: FileDragOptions, onEvent: (result: CallbackPayload) => void, source: DragData | null): Promise<void> {
  const channel = new Channel<CallbackPayload>();
  channel.onmessage = onEvent;
  return invoke("start_file_drag", { item: options.item, image: options.icon, source, onEvent: channel });
}

export type NativeFileDragEvent = (
  | { type: "enter" | "drop"; paths: string[]; position: { x: number; y: number }; source: DragData | null; /** Native GTK context is proven to belong to another source. */ externalSource?: boolean }
  | { type: "over"; position: { x: number; y: number } }
  | { type: "leave" }
) & { copyModifier?: boolean | null; observedAt?: number; observationClock?: string;
  /** Captured at the platform event, independently of renderer completion IPC. */
  completedGestureSequence?: number };

/** Exact HTML5 source retirement also fences a late native adoption command. */
export function endHtml5FileDrag(source: DragData, reason: "ended" | "owner-disposed"): Promise<void> {
  return invoke("end_html5_file_drag", { source, reason });
}
