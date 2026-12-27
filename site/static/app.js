// Плавное появление блоков при прокрутке и пауза видео для тех, кто просит меньше движения.
document.documentElement.classList.add("js");
addEventListener("DOMContentLoaded", () => {
  const blocks = document.querySelectorAll(".reveal");
  if (!("IntersectionObserver" in window)) return blocks.forEach((b) => b.classList.add("shown"));
  const seen = new IntersectionObserver((entries) => {
    for (const e of entries) if (e.isIntersecting) { e.target.classList.add("shown"); seen.unobserve(e.target); }
  }, { rootMargin: "0px 0px -10% 0px" });
  blocks.forEach((b) => seen.observe(b));

  const video = document.querySelector(".window video");
  if (video && matchMedia("(prefers-reduced-motion: reduce)").matches) { video.pause(); video.controls = true; }
});
