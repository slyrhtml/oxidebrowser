# ADR 0003: egui for the browser interface, Oxide's own code for pages

Status: accepted.

The tab strip, toolbar and settings use egui on winit and wgpu. egui gives text
editing, IME and clipboard support without a webview, and its immediate-mode
model keeps the interface code small.

Web page content is never drawn with egui widgets. It goes through Oxide's own
parse, style, layout and paint pipeline and is drawn into the same GPU surface.

Tauri was considered and left out: its value is in hosting a system webview,
which the dependency policy forbids.

Known cost: screen-reader support is not wired up yet.
