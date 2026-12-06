(() => {
  // Ignore touch-only devices where hovering cursors don't apply
  if (window.matchMedia("(hover: none) and (pointer: coarse)").matches) return;

  const SPRITE_DIR = "/cursors"; // Change to your actual folder path
  const SIZE = 32; // Rendered pixel size of the Ferris sprite

  const SPRITES = {
    default: `${SPRITE_DIR}/ferris.png`,
    smile: `${SPRITE_DIR}/ferris_smile.png`,
    thinking: `${SPRITE_DIR}/ferris_thinking.png`,
    question: `${SPRITE_DIR}/ferris_question.png`,
    worried: `${SPRITE_DIR}/ferris_worried.png`,
    party: `${SPRITE_DIR}/ferris_party.png`,
    unsafe: `${SPRITE_DIR}/unsafe_ferris.png`,
  };

  // Preload all sprites so switching expressions never flickers
  Object.values(SPRITES).forEach((src) => {
    const img = new Image();
    img.src = src;
  });

  // Hide system cursor everywhere and create the floating sprite element
  const style = document.createElement("style");
  style.textContent = `
    *, *::before, *::after { cursor: none !important; }
    #ferris-cursor {
      position: fixed;
      top: -16px;
      left: -16px;
      width: ${SIZE}px;
      height: ${SIZE}px;
      pointer-events: none;
      user-select: none;
      z-index: 2147483647;
      transform: translate3d(-100px, -100px, 0);
      will-change: transform;
    }
  `;
  document.head.appendChild(style);

  const cursorEl = document.createElement("img");
  cursorEl.id = "ferris-cursor";
  cursorEl.src = SPRITES.default;
  cursorEl.alt = "";
  cursorEl.setAttribute("aria-hidden", "true");
  document.body.appendChild(cursorEl);

  let x = -100;
  let y = -100;
  let rafId = null;
  let partyTimeout = null;
  let activeState = "default";

  function setSprite(state) {
    const next = SPRITES[state] ? state : "default";
    if (next === activeState) return;
    activeState = next;
    cursorEl.src = SPRITES[next];
  }

  function renderPosition() {
    rafId = null;
    // Offset slightly so the top-left of Ferris acts as the pointer tip
    cursorEl.style.transform = `translate3d(${Math.round(x)}px, ${Math.round(y)}px, 0)`;
  }

  function detectActionState(target) {
    if (!target || !(target instanceof Element)) return "default";

    // Explicit override via data-cursor="party|unsafe|worried|question|thinking|smile"
    const explicit = target.closest("[data-cursor]");
    if (explicit) return explicit.getAttribute("data-cursor");

    // Destructive / unsafe controls
    if (
      target.closest(
        'button[type="reset"], input[type="reset"], [data-danger="true"], .danger'
      )
    ) {
      return "unsafe";
    }

    // Disabled or invalid fields
    if (
      target.closest(":disabled, [aria-disabled='true'], [aria-invalid='true']")
    ) {
      return "worried";
    }

    // Text entry / editing
    if (
      target.closest(
        'input:not([type="button"]):not([type="submit"]):not([type="reset"]):not([type="checkbox"]):not([type="radio"]), textarea, [contenteditable="true"]'
      )
    ) {
      return "thinking";
    }

    // Help / tooltip elements
    if (target.closest('[aria-label*="help" i], [data-tooltip], [title]')) {
      return "question";
    }

    // Interactive / clickable elements
    if (
      target.closest(
        'a[href], button, [role="button"], select, label[for], input[type="checkbox"], input[type="radio"], summary'
      )
    ) {
      return "smile";
    }

    return "default";
  }

  window.addEventListener(
    "pointermove",
    (e) => {
      x = e.clientX;
      y = e.clientY;
      cursorEl.style.opacity = "1";

      if (!partyTimeout) {
        setSprite(detectActionState(e.target));
      }

      if (!rafId) {
        rafId = requestAnimationFrame(renderPosition);
      }
    },
    { passive: true }
  );

  // Celebrate briefly on click or form submit
  window.addEventListener(
    "pointerdown",
    (e) => {
      x = e.clientX;
      y = e.clientY;
      renderPosition();

      const state = detectActionState(e.target);
      if (state === "unsafe" || state === "worried") {
        setSprite(state);
        return;
      }

      setSprite("party");
      clearTimeout(partyTimeout);
      partyTimeout = setTimeout(() => {
        partyTimeout = null;
        setSprite(detectActionState(e.target));
      }, 350);
    },
    { passive: true }
  );

  document.addEventListener("submit", () => {
    setSprite("party");
    clearTimeout(partyTimeout);
    partyTimeout = setTimeout(() => {
      partyTimeout = null;
      setSprite("default");
    }, 600);
  });

  // Hide when pointer leaves the document/window
  document.addEventListener("pointerleave", () => {
    cursorEl.style.opacity = "0";
  });

  // Optional programmatic hook: window.setFerrisCursor("thinking" | "party" | null)
  window.setFerrisCursor = (state) => {
    clearTimeout(partyTimeout);
    partyTimeout = null;
    setSprite(state || "default");
  };
})();
