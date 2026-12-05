// vlkr landing: scroll effects and the particle field. No dependencies.
// With prefers-reduced-motion everything is shown in its final state and nothing moves.
(() => {
  const reduce = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const es = document.documentElement.lang.startsWith("es");
  const T = es
    ? { copy: "Copiar", copied: "Copiado", manual: "Selecciona y copia" }
    : { copy: "Copy", copied: "Copied", manual: "Select and copy" };
  const $ = (s, r = document) => r.querySelector(s);
  const $$ = (s, r = document) => [...r.querySelectorAll(s)];
  const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));

  /* ── bar turns solid after the first scroll ── */
  const bar = $(".bar");
  const onBar = () => bar.classList.toggle("solid", scrollY > 24);

  /* ── hero headline rises line by line ── */
  for (const line of $$(".hero .display .line")) line.innerHTML = `<span>${line.innerHTML}</span>`;
  const hero = $(".hero");
  (document.fonts?.ready ?? Promise.resolve()).then(() => requestAnimationFrame(() => hero.classList.add("on")));

  /* ── things that come in when they enter the view ── */
  const counted = new WeakSet();
  function countUp(b) {
    if (counted.has(b)) return;
    counted.add(b);
    const end = Number(b.dataset.count);
    const suffix = b.dataset.suffix ?? "";
    if (reduce || !end) return;
    const t0 = performance.now();
    const step = (t) => {
      const k = clamp((t - t0) / 1400);
      const e = 1 - Math.pow(1 - k, 3);
      b.textContent = Math.round(end * e) + suffix;
      if (k < 1) requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  }
  const io = new IntersectionObserver(
    (entries) => {
      for (const e of entries) {
        if (!e.isIntersecting) continue;
        e.target.classList.add("on");
        const b = e.target.querySelector("[data-count]");
        if (b) countUp(b);
        io.unobserve(e.target);
      }
    },
    { rootMargin: "0px 0px -12% 0px", threshold: 0.15 },
  );
  $$(".in, .num, .pr").forEach((el) => io.observe(el));

  /* ── the statement lights up word by word; data-hl lists the words in the accent ── */
  const reveal = $(".reveal");
  const HL = new Set((reveal.dataset.hl ?? "").toLowerCase().split(/\s+/).filter(Boolean));
  reveal.innerHTML = reveal.textContent
    .trim()
    .split(/\s+/)
    .map((w) => `<span class="w${HL.has(w.toLowerCase().replace(/[.,:;]$/, "")) ? " hl" : ""}">${w}</span>`)
    .join(" ");
  const words = $$(".w", reveal);

  /* ── how it decides: pinned, scrubbed by scroll ── */
  const how = $(".how");
  const demo = $(".demo");
  const stepsEl = $$(".steps li");
  const progress = $(".how-progress");
  const N = stepsEl.length;
  let step = -1;
  stepsEl.forEach((li, i) =>
    li.addEventListener("click", () => {
      const top = how.getBoundingClientRect().top + scrollY;
      const span = how.offsetHeight - innerHeight;
      scrollTo({ top: top + span * ((i + 0.55) / N), behavior: reduce ? "auto" : "smooth" });
    }),
  );

  const scan = $(".scan");
  const scanned = scan?.closest("section");

  function onScroll() {
    onBar();
    const vh = innerHeight;

    const r = reveal.getBoundingClientRect();
    const p = clamp((vh * 0.9 - r.top) / (r.height + vh * 0.45));
    const lit = reduce ? words.length : Math.round(p * words.length * 1.15);
    words.forEach((w, i) => w.classList.toggle("lit", i < lit));

    if (!reduce) {
      const hr = how.getBoundingClientRect();
      const hp = clamp(-hr.top / (how.offsetHeight - vh));
      const s = Math.min(N - 1, Math.floor(hp * N));
      const sub = hp * N - s;
      if (s !== step) {
        step = s;
        demo.dataset.step = String(s);
        stepsEl.forEach((li, i) => li.classList.toggle("on", i === s));
      }
      demo.classList.toggle("sel", s === 0 && sub > 0.35);
      progress.style.setProperty("--p", hp.toFixed(4));
    }

    if (scan) {
      const sr = scanned.getBoundingClientRect();
      scan.style.setProperty("--s", clamp((vh - sr.top) / (vh + sr.height * 0.4)).toFixed(4));
    }

    field.pick();
  }

  if (reduce) {
    demo.dataset.step = String(N - 1);
    stepsEl.forEach((li) => li.classList.add("on"));
  }

  /* ── copy buttons ── */
  for (const btn of $$(".copy")) {
    btn.textContent = T.copy;
    btn.addEventListener("click", async () => {
      const text = btn.parentElement.querySelector("pre").innerText.trim();
      try {
        await navigator.clipboard.writeText(text);
        btn.textContent = T.copied;
        btn.classList.add("done");
      } catch {
        btn.textContent = T.manual;
      }
      setTimeout(() => {
        btn.textContent = T.copy;
        btn.classList.remove("done");
      }, 1600);
    });
  }

  /* ── tabs: each .tabs group on its own; arrow keys move inside the group ── */
  for (const group of $$(".tabs")) {
    const tabs = $$('[role="tab"]', group);
    const select = (t) => {
      for (const x of tabs) {
        const on = x === t;
        x.setAttribute("aria-selected", String(on));
        x.tabIndex = on ? 0 : -1;
        document.getElementById(x.getAttribute("aria-controls")).hidden = !on;
      }
    };
    tabs.forEach((t, i) => {
      t.addEventListener("click", () => select(t));
      t.addEventListener("keydown", (e) => {
        if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
        const n = tabs[(i + (e.key === "ArrowRight" ? 1 : tabs.length - 1)) % tabs.length];
        select(n);
        n.focus();
      });
    });
  }

  /* ── particle field: one canvas behind the page; each section asks for a shape ── */
  const field = (() => {
    const cv = $("#field");
    const ctx = cv.getContext("2d");
    const sections = $$("[data-shape]");
    let W = 0, H = 0, dpr = 1, N = 0;
    let P = [];
    let shapes = {};
    let current = "";
    let alpha = 1, alphaTarget = 1;
    const mouse = { x: -9999, y: -9999 };
    let raf = 0;

    function sample(draw, bx, by, bw, bh) {
      const off = document.createElement("canvas");
      off.width = Math.max(1, Math.round(bw));
      off.height = Math.max(1, Math.round(bh));
      const c = off.getContext("2d");
      c.fillStyle = c.strokeStyle = "#fff";
      draw(c, off.width, off.height);
      const data = c.getImageData(0, 0, off.width, off.height).data;
      const pts = [];
      const gap = Math.max(3, Math.round(Math.sqrt((off.width * off.height) / (N * 2.2))));
      for (let y = 0; y < off.height; y += gap)
        for (let x = 0; x < off.width; x += gap) if (data[(y * off.width + x) * 4 + 3] > 120) pts.push([bx + x, by + y]);
      for (let i = pts.length - 1; i > 0; i--) {
        const j = (Math.random() * (i + 1)) | 0;
        [pts[i], pts[j]] = [pts[j], pts[i]];
      }
      return Array.from({ length: N }, (_, i) => pts[i % Math.max(1, pts.length)] ?? [Math.random() * W, Math.random() * H]);
    }

    const draws = {
      // an ID card with a photo and text lines, under a reading frame
      doc(c, w, h) {
        const cw = Math.min(w * 0.9, h * 1.3), ch = cw / 1.58;
        const x = (w - cw) / 2, y = (h - ch) / 2;
        c.lineWidth = cw * 0.025;
        c.beginPath(); c.roundRect(x, y, cw, ch, cw * 0.06); c.stroke();
        c.fillRect(x + cw * 0.08, y + ch * 0.24, cw * 0.24, ch * 0.5);
        const lx = x + cw * 0.4;
        [[0.26, 0.5], [0.42, 0.42], [0.6, 0.48], [0.74, 0.3]].forEach(([ry, rw]) => c.fillRect(lx, y + ch * ry, cw * rw, ch * 0.07));
        c.fillRect(x + cw * 0.08, y + ch * 0.1, cw * 0.36, ch * 0.05);
      },
      // four steps of a cascade, narrower as they go: tiers 0 to 3
      tiers(c, w, h) {
        const bh = h * 0.13, g = h * 0.08;
        for (let i = 0; i < 4; i++) {
          const bw = w * (0.9 - i * 0.17);
          c.beginPath(); c.roundRect((w - bw) / 2 + i * w * 0.06, h * 0.08 + i * (bh + g), bw, bh, bh * 0.3); c.fill();
        }
      },
      // a check inside a frame: what the validators say
      check(c, w, h) {
        const s = Math.min(w, h) * 0.86;
        c.save();
        c.translate((w - s) / 2, (h - s) / 2);
        c.lineWidth = s * 0.06;
        c.beginPath(); c.roundRect(s * 0.04, s * 0.04, s * 0.92, s * 0.92, s * 0.16); c.stroke();
        c.lineWidth = s * 0.09; c.lineCap = "round"; c.lineJoin = "round";
        c.beginPath(); c.moveTo(s * 0.26, s * 0.52); c.lineTo(s * 0.43, s * 0.68); c.lineTo(s * 0.74, s * 0.34); c.stroke();
        c.restore();
      },
      braces(c, w, h) {
        c.font = `800 ${Math.min(h * 0.9, w * 0.42)}px Inter, system-ui, sans-serif`;
        c.textAlign = "center";
        c.textBaseline = "middle";
        c.fillText("{ }", w / 2, h / 2);
      },
      // the vlkr mark: a double chevron
      mark(c, w, h) {
        const s = Math.min(w, h) * 0.9;
        c.save();
        c.translate((w - s) / 2, (h - s) / 2);
        c.lineWidth = s * 0.1; c.lineCap = "round"; c.lineJoin = "round";
        c.beginPath(); c.moveTo(s * 0.12, s * 0.2); c.lineTo(s * 0.5, s * 0.84); c.lineTo(s * 0.88, s * 0.2); c.stroke();
        c.beginPath(); c.moveTo(s * 0.34, s * 0.2); c.lineTo(s * 0.5, s * 0.48); c.lineTo(s * 0.66, s * 0.2); c.stroke();
        c.restore();
      },
    };

    function build() {
      dpr = Math.min(2, devicePixelRatio || 1);
      W = innerWidth;
      H = innerHeight;
      cv.width = W * dpr;
      cv.height = H * dpr;
      const mobile = W < 760;
      N = mobile ? 700 : 1700;
      const side = mobile
        ? { x: W * 0.38, y: H * 0.1, w: W * 0.58, h: H * 0.28 }
        : { x: W * 0.56, y: H * 0.1, w: W * 0.4, h: H * 0.56 };
      const mid = mobile ? { x: W * 0.15, y: H * 0.18, w: W * 0.7, h: H * 0.34 } : { x: W * 0.6, y: H * 0.2, w: W * 0.34, h: H * 0.6 };
      const center = { x: W * 0.3, y: H * 0.1, w: W * 0.4, h: H * 0.42 };
      shapes = {
        doc: sample(draws.doc, side.x, side.y, side.w, side.h),
        tiers: sample(draws.tiers, mid.x, mid.y, mid.w, mid.h),
        check: sample(draws.check, mid.x, mid.y, mid.w, mid.h),
        braces: sample(draws.braces, mid.x, mid.y, mid.w, mid.h),
        mark: sample(draws.mark, center.x, center.y, center.w, center.h),
      };
      if (P.length !== N) {
        P = Array.from({ length: N }, () => ({
          x: Math.random() * W,
          y: Math.random() * H,
          tx: 0, ty: 0,
          vx: (Math.random() - 0.5) * 0.25,
          vy: (Math.random() - 0.5) * 0.25,
          s: 0.6 + Math.random() * 1.1,
          c: Math.random() < 0.16 ? "255,90,100" : Math.random() < 0.08 ? "255,197,61" : "236,220,218",
          d: 0.35 + Math.random() * 0.6,
        }));
      }
      current = "";
      pick(true);
    }

    function setShape(name) {
      if (name === current) return;
      current = name;
      const pts = shapes[name];
      alphaTarget = name === "none" ? 0.22 : name === "scatter" ? 0.55 : 1;
      P.forEach((p, i) => {
        if (pts) {
          p.tx = pts[i][0] + (Math.random() - 0.5) * 2;
          p.ty = pts[i][1] + (Math.random() - 0.5) * 2;
          p.free = false;
        } else {
          p.tx = Math.random() * W;
          p.ty = Math.random() * H;
          p.free = true;
        }
      });
      if (reduce) {
        alpha = alphaTarget;
        P.forEach((p) => { p.x = p.tx; p.y = p.ty; });
        draw();
      }
    }

    function pick(force) {
      const mid = innerHeight * 0.5;
      let name = "scatter";
      for (const s of sections) {
        const r = s.getBoundingClientRect();
        if (r.top <= mid && r.bottom > mid) { name = s.dataset.shape; break; }
      }
      if (force) current = "";
      setShape(name);
    }

    function draw() {
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, W, H);
      for (const p of P) {
        ctx.globalAlpha = p.d * alpha;
        ctx.fillStyle = `rgb(${p.c})`;
        ctx.fillRect(p.x, p.y, p.s, p.s);
      }
    }

    function tick() {
      alpha += (alphaTarget - alpha) * 0.05;
      for (const p of P) {
        if (p.free) {
          p.tx += p.vx; p.ty += p.vy;
          if (p.tx < 0 || p.tx > W) p.vx *= -1;
          if (p.ty < 0 || p.ty > H) p.vy *= -1;
        }
        p.x += (p.tx - p.x) * 0.055;
        p.y += (p.ty - p.y) * 0.055;
        const dx = p.x - mouse.x, dy = p.y - mouse.y, d2 = dx * dx + dy * dy;
        if (d2 < 8100) {
          const f = (1 - d2 / 8100) * 6;
          const d = Math.sqrt(d2) || 1;
          p.x += (dx / d) * f;
          p.y += (dy / d) * f;
        }
      }
      draw();
      raf = requestAnimationFrame(tick);
    }

    if (!reduce) {
      addEventListener("pointermove", (e) => { mouse.x = e.clientX; mouse.y = e.clientY; }, { passive: true });
      document.addEventListener("pointerleave", () => { mouse.x = mouse.y = -9999; });
      document.addEventListener("visibilitychange", () => {
        cancelAnimationFrame(raf);
        if (!document.hidden) raf = requestAnimationFrame(tick);
      });
    }
    let rt = 0;
    addEventListener("resize", () => { clearTimeout(rt); rt = setTimeout(build, 150); });

    return {
      start() {
        build();
        if (reduce) draw();
        else raf = requestAnimationFrame(tick);
      },
      pick: () => pick(false),
    };
  })();

  (document.fonts?.ready ?? Promise.resolve()).then(() => {
    field.start();
    onScroll();
  });
  addEventListener("scroll", () => requestAnimationFrame(onScroll), { passive: true });
  onScroll();
})();
