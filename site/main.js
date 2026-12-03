// Small, dependency-free behaviours for the static landing page.

const header = document.querySelector("[data-header]");
const menuButton = document.querySelector("[data-menu-button]");
const primaryNav = document.getElementById("primary-nav");

function setMenu(open) {
  if (!header || !menuButton) return;
  header.classList.toggle("nav-open", open);
  menuButton.setAttribute("aria-expanded", String(open));
  menuButton.querySelector(".sr-only").textContent = open
    ? "Close menu"
    : "Open menu";
}

if (menuButton) {
  menuButton.addEventListener("click", () => {
    const open = !header.classList.contains("nav-open");
    setMenu(open);
    if (open) {
      primaryNav?.querySelector("a")?.focus();
    }
  });
}

if (primaryNav) {
  primaryNav.addEventListener("click", (event) => {
    if (event.target instanceof Element && event.target.closest("a")) {
      setMenu(false);
    }
  });
}

document.addEventListener("keydown", (event) => {
  if (event.key !== "Escape" || !header?.classList.contains("nav-open")) {
    return;
  }
  setMenu(false);
  menuButton?.focus();
});

document.addEventListener("click", (event) => {
  if (
    !header?.classList.contains("nav-open") ||
    !(event.target instanceof Node) ||
    header.contains(event.target)
  ) {
    return;
  }
  setMenu(false);
});

window.addEventListener("resize", () => {
  if (window.innerWidth > 900) setMenu(false);
});

function updateHeader() {
  if (!header) return;
  header.classList.toggle("is-scrolled", window.scrollY > 8);
}

window.addEventListener("scroll", updateHeader, { passive: true });
updateHeader();
