// The vault's secret form (spec/26 R-10.56, R-13.38; BACKLOG B-79): its own window, opened by `/vault add` or `/vault replace`.
// The value goes from this page to `vault_form_save` (src-tauri/src/vault/mod.rs), which takes it only from this window, and
// nowhere else: not to the panel, not to the model, not to a log. Nothing here needs the model.
import "../shared/specs/lumi/core/web/tokens/src/tokens.scss";
import "./vault-form.css";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { inWords } from "./errors";

const q = new URLSearchParams(location.search);
const $ = (id: string) => document.getElementById(id) as HTMLInputElement;
const site = $("site"), field = $("field"), value = $("value"), status = document.getElementById("status")!;
site.value = q.get("site") ?? "";
field.value = q.get("field") ?? "password";
if (q.get("mode") === "replace") { site.readOnly = true; document.title = "Vault — replace a value"; }
(site.value ? value : site).focus();



document.getElementById("cancel")!.addEventListener("click", () => { value.value = ""; void getCurrentWindow().close(); });
document.getElementById("form")!.addEventListener("submit", async (e) => {
  e.preventDefault();
  const typed = value.value;
  value.value = "";
  try {
    status.textContent = await invoke<string>("vault_form_save", { site: site.value.trim(), field: field.value.trim(), value: typed });
    setTimeout(() => void getCurrentWindow().close(), 900);
  } catch (error) {
    status.textContent = inWords(error);
  }
});
