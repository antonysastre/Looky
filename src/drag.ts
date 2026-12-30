const SLOP = 6;

export interface Drag {
  label: string;
  move(x: number, y: number): boolean;
  drop(x: number, y: number): void;
  cancel(): void;
}

export function watchDrag(down: PointerEvent, begin: () => Drag | null) {
  let drag: Drag | null = null;
  let started = false;
  const ghost = document.createElement("div");
  ghost.className = "drag-ghost";

  const move = (e: PointerEvent) => {
    if (!started) {
      if (Math.hypot(e.clientX - down.clientX, e.clientY - down.clientY) < SLOP) return;
      started = true;
      drag = begin();
      if (!drag) return;
      ghost.textContent = drag.label;
      document.body.append(ghost);
    }
    if (!drag) return;
    ghost.style.transform = `translate(${e.clientX + 14}px, ${e.clientY + 16}px)`;
    ghost.classList.toggle("ready", drag.move(e.clientX, e.clientY));
  };

  const abort = () => {
    ghost.remove();
    drag?.cancel();
    drag = null;
  };

  const key = (e: KeyboardEvent) => {
    if (e.key !== "Escape" || !drag) return;
    e.preventDefault();
    e.stopPropagation();
    abort();
  };

  const end = (e: PointerEvent) => {
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", end);
    window.removeEventListener("pointercancel", end);
    window.removeEventListener("keydown", key, true);
    if (started) swallowClick();
    if (e.type !== "pointerup" || !drag) return abort();
    ghost.remove();
    drag.drop(e.clientX, e.clientY);
  };

  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", end);
  window.addEventListener("pointercancel", end);
  window.addEventListener("keydown", key, true);
}

function swallowClick() {
  const swallow = (e: Event) => {
    e.stopPropagation();
    e.preventDefault();
  };
  window.addEventListener("click", swallow, { capture: true, once: true });
  window.setTimeout(() => window.removeEventListener("click", swallow, true));
}
