const svg = (body: string) =>
  `<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;

export const icons = {
  play: `<svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><path d="M8 5.5v13l10.5-6.5z" fill="currentColor"/></svg>`,
  folder: svg(`<path d="M3 7.5A1.5 1.5 0 0 1 4.5 6H9l2 2h8.5A1.5 1.5 0 0 1 21 9.5v8a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z"/>`),
  close: svg(`<path d="M6 6l12 12M18 6L6 18"/>`),
  prev: svg(`<path d="M15 5l-7 7 7 7"/>`),
  next: svg(`<path d="M9 5l7 7-7 7"/>`),
  info: svg(`<circle cx="12" cy="12" r="9"/><path d="M12 11v5.5M12 7.6v.1"/>`),
  trash: svg(`<path d="M4 7h16M9.5 7V4.5h5V7M6.5 7l1 13h9l1-13"/>`),
  reveal: svg(`<path d="M14 4h6v6M20 4l-8.5 8.5M18 14v4.5A1.5 1.5 0 0 1 16.5 20h-11A1.5 1.5 0 0 1 4 18.5v-11A1.5 1.5 0 0 1 5.5 6H10"/>`),
  slideshow: svg(`<rect x="3" y="5" width="18" height="14" rx="1.5"/><path d="M10 9.5v5l4.5-2.5z" fill="currentColor"/>`),
  pause: svg(`<rect x="3" y="5" width="18" height="14" rx="1.5"/><path d="M10 9.5v5M14 9.5v5"/>`),
  sortFolders: svg(`<path d="M3 7.5A1.5 1.5 0 0 1 4.5 6H9l2 2h8.5A1.5 1.5 0 0 1 21 9.5v8a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z"/><path d="M12 10.5v5.5M9.5 13.5L12 16l2.5-2.5"/>`),
  jobs: svg(`<path d="M4 6h10M4 12h7M4 18h10"/><path d="M17 9v6M14.5 12.5L17 15l2.5-2.5"/>`),
  stitch: svg(`<rect x="2.5" y="6" width="8" height="12" rx="1.5"/><rect x="13.5" y="6" width="8" height="12" rx="1.5"/><path d="M10.5 12h3"/>`),
  subfolders: svg(`<path d="M4 3.5v12A1.5 1.5 0 0 0 5.5 17H9M4 7.5h5"/><path d="M11 5.5A1 1 0 0 1 12 4.5h2.3l1.2 1.4H20a1 1 0 0 1 1 1V10a1 1 0 0 1-1 1h-8a1 1 0 0 1-1-1z"/><path d="M11 15.5a1 1 0 0 1 1-1h2.3l1.2 1.4H20a1 1 0 0 1 1 1V19a1 1 0 0 1-1 1h-8a1 1 0 0 1-1-1z"/>`),
  group: svg(`<path d="M3.5 4h6M3.5 13.5h6"/><rect x="3.5" y="6.5" width="6" height="4" rx="1"/><rect x="11.5" y="6.5" width="9" height="4" rx="1"/><rect x="3.5" y="16" width="9" height="4" rx="1"/><rect x="14.5" y="16" width="6" height="4" rx="1"/>`),
  search: svg(`<circle cx="11" cy="11" r="6.5"/><path d="M16 16l4 4"/>`),
  small: `<svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor" aria-hidden="true"><rect x="4" y="4" width="7" height="7" rx="1"/><rect x="13" y="4" width="7" height="7" rx="1"/><rect x="4" y="13" width="7" height="7" rx="1"/><rect x="13" y="13" width="7" height="7" rx="1"/></svg>`,
  large: `<svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="1.5"/></svg>`,
  background: svg(`<circle cx="12" cy="12" r="8.5"/><path d="M12 3.5v17A8.5 8.5 0 0 0 12 3.5z" fill="currentColor"/>`),
};
