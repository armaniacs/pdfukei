// Adds a separator to the transparent header once the page scrolls.
const header = document.querySelector(".site-header:not(.solid)");
if (header) {
  const update = () => header.classList.toggle("scrolled", window.scrollY > 12);
  update();
  window.addEventListener("scroll", update, { passive: true });
}
