"use strict";

// Verso's mobile label works with a pointer. Enhance it with a real button
// for keyboard navigation and close the panel on local chapter links.
(() => {
  const label = document.getElementById("toggle-toc-click");
  const toggle = document.getElementById("toggle-toc");
  const nav = document.getElementById("toc");
  const main = document.querySelector("main");
  const mobile = matchMedia("(max-width: 700px)");
  const button = document.createElement("button");
  button.type = "button";
  button.id = label.id;
  button.setAttribute("aria-label", "Table of contents");
  button.setAttribute("aria-controls", nav.id);
  button.append(...label.childNodes);
  label.replaceWith(button);

  function show(open) {
    toggle.checked = mobile.matches && open;
    button.setAttribute("aria-expanded", String(toggle.checked));
    nav.inert = mobile.matches && !toggle.checked;
    main.inert = toggle.checked;
  }
  button.addEventListener("click", () => show(!toggle.checked));
  mobile.addEventListener("change", () => show(false));
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && toggle.checked) {
      show(false);
      button.focus();
    }
  });
  nav.addEventListener("click", event => {
    if (toggle.checked && event.target.closest('a[href^="#"]')) show(false);
  });
  window.addEventListener("pageshow", () => show(false));
  show(false);
})();
