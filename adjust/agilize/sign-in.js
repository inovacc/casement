// Agilize's sign-in sent by the page itself, once the vault filled it (operator, 2026-11-26). Proven first by hand in the
// live page's DevTools console: `document.querySelector('#kc-login').click()` on the form `kc-form-login`, with the fields
// `username` and `password` filled, signed in (an earlier application of the same author, 2026-11-26).
//
// Proven again in Casement (PID 38688): the vault filled both fields, this function run once from the console sent the
// form and the page went to apps.agilizecontabilidade.com.br/cliente. After that navigation the function is gone: the page
// loads it again with every document (it is injected at load, `apps\agilize\scripts\sign-in.js`).
//
// It runs on the Agilize sign-in host only. It waits up to 20 s for the state "both fields filled, no refusal showing, one
// enabled Entrar", presses Entrar once, and does not press again in this tab for one minute (a refused password brings the
// same form back). It never reads a value out of the page: it only asks whether a field is empty.
function casementAgilizeSignIn(w) {
  var d = w.document;
  if (w.location.hostname !== "sso.agilizecontabilidade.com.br") return "elsewhere";
  var KEY = "casement.signin.agilize";
  var last = Number(w.sessionStorage.getItem(KEY) || 0);
  if (Date.now() - last < 60000) return "pressed_recently";
  var shown = function (e) { var r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; };
  var state = function () {
    var f = d.getElementById("kc-form-login");
    if (!f) return "no_form";
    var u = f.querySelector("[name=username]"), p = f.querySelector("[name=password]"), b = f.querySelector("#kc-login");
    if (!u || !p || !b) return "no_fields";
    var refusals = d.querySelectorAll("[role=alert], #input-error, .kc-feedback-text");
    for (var i = 0; i < refusals.length; i++) if (shown(refusals[i]) && refusals[i].textContent.trim()) return "refused";
    if (b.disabled || !u.value || !p.value) return "not_filled";
    return b;
  };
  var tries = 0;
  var timer = w.setInterval(function () {
    var s = state();
    tries += 1;
    if (typeof s !== "string") {
      w.clearInterval(timer);
      w.sessionStorage.setItem(KEY, String(Date.now()));
      s.click();
    } else if (s === "refused" || tries > 40) {
      w.clearInterval(timer);
    }
  }, 500);
  return "waiting";
}

casementAgilizeSignIn(window);
