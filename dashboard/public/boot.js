// Before the first picture: the colours this browser used last time.
try {
  var t = (JSON.parse(localStorage.getItem("nuvora-ui")) || {}).theme || "dark";
  document.documentElement.dataset.theme = t === "auto" ? (matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark") : t;
} catch (e) { /* private window */ }
