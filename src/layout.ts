export interface Cell {
  index: number;
  left: number;
  width: number;
}

export interface Row {
  top: number;
  height: number;
  cells: Cell[];
}

export interface Span {
  start: number;
  end: number;
}

export interface Header {
  top: number;
  section: number;
}

export interface Layout {
  rows: Row[];
  headers: Header[];
  height: number;
}

export interface Metrics {
  width: number;
  rowHeight: number;
  gap: number;
  padding: number;
  headerHeight: number;
}

export function justify(aspects: number[], sections: Span[], m: Metrics): Layout {
  const rows: Row[] = [];
  const headers: Header[] = [];
  const inner = Math.max(m.width - m.padding * 2, 1);
  const maxAspect = inner / m.rowHeight;
  const clamp = (a: number) => Math.min(Math.max(a, 0.25), maxAspect);
  const spans = sections.length ? sections : [{ start: 0, end: aspects.length }];
  let top = m.padding;

  spans.forEach((span, s) => {
    if (sections.length) {
      headers.push({ top, section: s });
      top += m.headerHeight;
    }
    let start = span.start;
    while (start < span.end) {
      let sum = 0;
      let end = start;
      while (end < span.end) {
        sum += clamp(aspects[end]);
        end++;
        if (sum * m.rowHeight + (end - start - 1) * m.gap >= inner) break;
      }

      const gaps = (end - start - 1) * m.gap;
      const full = sum * m.rowHeight + gaps >= inner;
      const height = full ? (inner - gaps) / sum : m.rowHeight;

      const cells: Cell[] = [];
      let left = m.padding;
      for (let i = start; i < end; i++) {
        const w = clamp(aspects[i]) * height;
        cells.push({ index: i, left, width: w });
        left += w + m.gap;
      }
      if (full) {
        const last = cells[cells.length - 1];
        last.width = m.padding + inner - last.left;
      }

      rows.push({ top, height, cells });
      top += height + m.gap;
      start = end;
    }
  });

  return { rows, headers, height: top - m.gap + m.padding };
}

export function firstRowBelow(rows: Row[], y: number) {
  let lo = 0;
  let hi = rows.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (rows[mid].top + rows[mid].height < y) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}
