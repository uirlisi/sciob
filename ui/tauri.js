// The Tauri API, injected as window.__TAURI__ (app.withGlobalTauri in
// tauri.conf.json), so there's no npm package or bundler.
export const { invoke, Channel } = window.__TAURI__.core;
export const { listen } = window.__TAURI__.event;
