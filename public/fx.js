// Oxidize page effects. Load with <script defer src="/fx.js"> AFTER /lenis.min.js.
//
// Rule for this file: it only adds/removes classes, inline styles and
// CSS variables on elements that already exist. It never creates, moves or
// removes DOM nodes, so it cannot break Leptos hydration.

(() => {
    "use strict";
    if (window.__fx) return;
    window.__fx = true;

    const root = document.documentElement;
    const reduce = matchMedia("(prefers-reduced-motion: reduce)").matches;
    const fine = matchMedia("(pointer: fine)").matches;
    const $ = (sel, scope = document) => scope.querySelector(sel);
    const $$ = (sel, scope = document) => [...scope.querySelectorAll(sel)];
    const clamp = (v, a, b) => Math.max(a, Math.min(b, v));

    const CURSOR_DIR = "/cursors";
    const CURSORS = {
        default: `url("${CURSOR_DIR}/ferris.png")`,
        smile: `url("${CURSOR_DIR}/ferris_smile.png")`,
        thinking: `url("${CURSOR_DIR}/ferris_thinking.png")`,
        question: `url("${CURSOR_DIR}/ferris_question.png")`,
        worried: `url("${CURSOR_DIR}/ferris_worried.png")`,
        party: `url("${CURSOR_DIR}/ferris_party.png")`,
        unsafe: `url("${CURSOR_DIR}/unsafe_ferris.png")`,
    };

    // ───────────── smooth scrolling (Lenis) ─────────────
    function smoothScroll() {
        if (typeof Lenis !== "function") return;
        window.__lenis = new Lenis({
            autoRaf: true, // Lenis runs its own requestAnimationFrame loop
            lerp: 0.1, // lower = floatier
            anchors: { offset: -64 }, // #faq links glide, clear of the sticky nav
            allowNestedScroll: true, // the code editor / console still scroll normally
        });
    }

    // ───────────── reveal on scroll ─────────────
    // Elements with class "rv" fade/slide in the first time they enter view.
    // Ones that arrive in the same frame are staggered left to right.
    function reveals() {
        const skip = (el) => el.closest(".hero"); // hero animates on load with pure CSS

        const io = new IntersectionObserver(
            (entries) => {
                const hits = entries
                    .filter((e) => e.isIntersecting)
                    .sort(
                        (a, b) =>
                            a.boundingClientRect.top - b.boundingClientRect.top ||
                            a.boundingClientRect.left - b.boundingClientRect.left,
                    );
                hits.forEach((e, i) => {
                    e.target.style.setProperty("--d", Math.min(i, 6) * 90 + "ms");
                    e.target.classList.add("is-in");
                    io.unobserve(e.target);
                });
            },
            { threshold: 0.12, rootMargin: "0px 0px -8% 0px" },
        );

        const watch = (el) => {
            if (!skip(el)) io.observe(el);
        };
        $$(".rv").forEach(watch);

        // pick up anything Leptos adds later
        new MutationObserver((records) => {
            for (const r of records) {
                for (const n of r.addedNodes) {
                    if (n.nodeType !== 1) continue;
                    if (n.matches(".rv")) watch(n);
                    $$(".rv", n).forEach(watch);
                }
            }
        }).observe(document.body, { childList: true, subtree: true });
    }

    // ───────────── scroll-linked effects ─────────────
    function scrollFx() {
        const bar = $(".progress");
        const nav = $(".top");
        const bg = $(".fx-bg");

        // photos drift at different speeds as you scroll past
        const speeds = [0.07, -0.06, 0.05, -0.08, 0.06, -0.05];
        const drifters = [
            ...$$(".photo.float-l, .photo.float-r, .photo.head, .photo.side"),
            ...$$(".wall-grid .photo"),
        ].map((el, i) => ({ el, k: speeds[i % speeds.length], off: 0 }));

        let queued = false;
        const update = () => {
            queued = false;
            const y = scrollY;
            const max = root.scrollHeight - innerHeight;

            bar?.style.setProperty("--p", max > 0 ? (y / max).toFixed(4) : "0");
            nav?.classList.toggle("scrolled", y > 8);
            bg?.style.setProperty("--sy", y.toFixed(0) + "px");

            const mid = innerHeight / 2;
            for (const d of drifters) {
                const r = d.el.getBoundingClientRect();
                if (r.width === 0 || r.bottom < -200 || r.top > innerHeight + 200) continue;
                const base = r.top + r.height / 2 - d.off; // remove our own shift first
                d.off = clamp((base - mid) * d.k, -40, 40);
                d.el.style.setProperty("--py", d.off.toFixed(1) + "px");
            }
        };
        const queue = () => {
            if (!queued) {
                queued = true;
                requestAnimationFrame(update);
            }
        };

        addEventListener("scroll", queue, { passive: true });
        addEventListener("resize", queue);
        update();
    }

    // ───────────── mouse: spotlight, Ferris cursor, hero parallax ─────────────
    function pointerFx() {
        const bg = $(".fx-bg");
        const cursor = $(".cursor");
        const hero = $(".hero-img");

        let tx = innerWidth / 2;
        let ty = innerHeight / 3;
        let x = tx, y = ty; // eased position (spotlight, parallax)
        let rx = tx, ry = ty; // faster eased position (cursor)
        let raf = 0;
        let activeState = "default";
        let partyTimer = 0;

        // Preload PNG sprites so expression swaps don't flash
        if (cursor) {
            Object.values(CURSORS).forEach((urlStr) => {
                const match = urlStr.match(/url\("([^"]+)"\)/);
                if (match) {
                    const img = new Image();
                    img.src = match[1];
                }
            });
        }

        const applyState = (state) => {
            if (!cursor) return;
            const next = CURSORS[state] ? state : "default";
            if (next === activeState && cursor.style.getPropertyValue("--cursor-img")) return;
            activeState = next;
            cursor.dataset.cursorState = next;
            cursor.style.setProperty("--cursor-img", CURSORS[next]);
        };

        const detectState = (target) => {
            if (!target || !(target instanceof Element)) return "default";

            const explicit = target.closest("[data-cursor]");
            if (explicit) return explicit.getAttribute("data-cursor");

            if (target.closest('button[type="reset"], input[type="reset"], [data-danger="true"], .danger')) {
                return "unsafe";
            }

            if (target.closest(":disabled, [aria-disabled='true'], [aria-invalid='true']")) {
                return "worried";
            }

            if (
                target.closest(
                    'input:not([type="button"]):not([type="submit"]):not([type="reset"]):not([type="checkbox"]):not([type="radio"]), textarea, [contenteditable="true"]',
                )
            ) {
                return "thinking";
            }

            if (target.closest('[aria-label*="help" i], [data-tooltip], [title]')) {
                return "question";
            }

            if (target.closest("a[href], button, [role='button'], select, label[for], summary")) {
                return "smile";
            }

            return "default";
        };

        if (cursor) {
            root.classList.add("fx-ferris-cursor");
            applyState("default");
        }

        const loop = () => {
            x += (tx - x) * 0.1;
            y += (ty - y) * 0.1;
            rx += (tx - rx) * 0.25;
            ry += (ty - ry) * 0.25;

            if (bg) {
                bg.style.setProperty("--mx", x.toFixed(1) + "px");
                bg.style.setProperty("--my", y.toFixed(1) + "px");
            }
            if (cursor) {
                cursor.style.translate = `${rx.toFixed(1)}px ${ry.toFixed(1)}px`;
            }
            if (hero) {
                hero.style.setProperty("--nx", ((x / innerWidth) * 2 - 1).toFixed(3));
                hero.style.setProperty("--ny", ((y / innerHeight) * 2 - 1).toFixed(3));
            }

            const settled =
                Math.abs(tx - x) < 0.2 && Math.abs(ty - y) < 0.2 &&
                Math.abs(tx - rx) < 0.2 && Math.abs(ty - ry) < 0.2;
            raf = settled ? 0 : requestAnimationFrame(loop); // sleeps when the mouse stops
        };
        const kick = () => {
            if (!raf) raf = requestAnimationFrame(loop);
        };

        addEventListener(
            "pointermove",
            (e) => {
                if (e.pointerType === "touch") return;
                tx = e.clientX;
                ty = e.clientY;
                root.classList.add("fx-mouse");

                if (cursor && !partyTimer) {
                    const state = detectState(e.target);
                    applyState(state);
                    cursor.classList.toggle("is-link", state === "smile");
                }

                kick();
            },
            { passive: true },
        );
        addEventListener("mouseout", (e) => {
            if (!e.relatedTarget) root.classList.remove("fx-mouse"); // left the window
        });

        if (cursor) {
            addEventListener("pointerdown", (e) => {
                cursor.classList.add("is-down");
                const state = detectState(e.target);
                if (state === "unsafe" || state === "worried") {
                    applyState(state);
                    return;
                }
                applyState("party");
                clearTimeout(partyTimer);
                partyTimer = setTimeout(() => {
                    partyTimer = 0;
                    const nextState = detectState(e.target);
                    applyState(nextState);
                    cursor.classList.toggle("is-link", nextState === "smile");
                }, 350);
            });
            addEventListener("pointerup", () => cursor.classList.remove("is-down"));
            document.addEventListener("submit", () => {
                applyState("party");
                clearTimeout(partyTimer);
                partyTimer = setTimeout(() => {
                    partyTimer = 0;
                    applyState("default");
                    cursor.classList.remove("is-link");
                }, 600);
            });
        }
    }

    // ───────────── magnetic buttons ─────────────
    function magnets() {
        let cur = null;
        const release = () => {
            if (cur) cur.style.translate = "";
            cur = null;
        };
        addEventListener(
            "pointermove",
            (e) => {
                const b = e.target.closest?.(".btn:not(:disabled)");
                if (b !== cur) release();
                if (!b) return;
                cur = b;
                const r = b.getBoundingClientRect();
                const dx = (e.clientX - r.left - r.width / 2) * 0.22;
                const dy = (e.clientY - r.top - r.height / 2) * 0.32;
                b.style.translate = `${dx.toFixed(1)}px ${dy.toFixed(1)}px`;
            },
            { passive: true },
        );
        addEventListener("blur", release);
    }

    // ───────────── go ─────────────
    function start() {
        root.classList.add("fx-ready"); // cancels the CSS "show everything" failsafe
        if (reduce) return; // reduced motion: no smooth scroll, parallax or cursor
        smoothScroll();
        reveals();
        scrollFx();
        if (fine) {
            pointerFx();
            magnets();
        }
    }

    if (document.readyState === "loading") {
        document.addEventListener("DOMContentLoaded", start);
    } else {
        start();
    }
})();
