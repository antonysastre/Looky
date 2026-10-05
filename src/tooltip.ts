const SHOW_DELAY = 450;
const WARM_WINDOW = 600;
const OFFSET = 8;
const EDGE = 8;

export function installTooltips() {
  const tip = document.createElement("div");
  tip.className = "tip";
  tip.setAttribute("role", "tooltip");
  tip.id = "tip";
  tip.hidden = true;
  document.body.append(tip);

  let owner: HTMLElement | null = null;
  let showTimer = 0;
  let hiddenAt = 0;

  const show = (el: HTMLElement) => {
    const label = el.dataset.tip;
    if (!label || !el.isConnected) return;
    const key = el.dataset.key;
    tip.replaceChildren(label);
    if (key) {
      const kbd = document.createElement("kbd");
      kbd.textContent = key;
      tip.append(kbd);
    }
    tip.hidden = false;
    el.setAttribute("aria-describedby", tip.id);

    const target = el.getBoundingClientRect();
    const box = tip.getBoundingClientRect();
    const below = target.bottom + OFFSET + box.height <= window.innerHeight - EDGE;
    const top = below ? target.bottom + OFFSET : target.top - OFFSET - box.height;
    const left = Math.min(
      Math.max(target.left + target.width / 2 - box.width / 2, EDGE),
      window.innerWidth - box.width - EDGE,
    );
    tip.style.transform = `translate(${Math.round(left)}px, ${Math.round(top)}px)`;
  };

  const hide = () => {
    clearTimeout(showTimer);
    if (!tip.hidden) hiddenAt = performance.now();
    tip.hidden = true;
    owner?.removeAttribute("aria-describedby");
    owner = null;
  };

  const arm = (el: HTMLElement) => {
    if (el === owner) return;
    hide();
    owner = el;
    const warm = performance.now() - hiddenAt < WARM_WINDOW;
    showTimer = window.setTimeout(() => owner === el && show(el), warm ? 0 : SHOW_DELAY);
  };

  const tipTarget = (node: EventTarget | null) =>
    node instanceof Element ? node.closest<HTMLElement>("[data-tip]") : null;

  document.addEventListener("pointerover", (e) => {
    const el = tipTarget(e.target);
    if (el) arm(el);
    else if (owner) hide();
  });
  document.addEventListener("pointerout", (e) => {
    if (owner && !owner.contains(e.relatedTarget as Node | null)) hide();
  });
  document.addEventListener("focusin", (e) => {
    const el = tipTarget(e.target);
    if (el?.matches(":focus-visible")) arm(el);
  });
  document.addEventListener("focusout", hide);
  document.addEventListener("pointerdown", hide, true);
  document.addEventListener("keydown", (e) => {
    if (e.key !== "Tab") hide();
  }, true);
  document.addEventListener("scroll", hide, true);
  window.addEventListener("blur", hide);
}
