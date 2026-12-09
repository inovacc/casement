// Copied from an earlier application of the same author (its sites/linkedin/lib/state.js at 6210583; operator, 2026-11-25: the hunter reads a LinkedIn profile's experience and current company). Unchanged below this line.
// linkedin lib/state.js -- what kind of page is this, before reading it as a profile. Plain
// function declarations; liFind, liTag, liAttr, liFold come from lib/dom.js and lib/sections.js.
//
// States: ok, limited (a profile seen in part), auth_required (sign-in wall, authwall, checkpoint), rate_limited,
// not_found. Structure first (the address, a sign-in form's session_key field), then the page's title and first
// heading against English, Portuguese and Spanish wording, because those pages carry no markup that names them.

var LI_AUTH_PATH = /^\/(authwall|login|uas\/|checkpoint\/|signup|start\/join|m\/login)/i;
var LI_AUTH_TEXT = /(^|[^a-z])(sign in|log in|join linkedin|sign up|entrar|fazer login|inscreva-se|cadastre-se|iniciar sesion|inicia sesion|unete a linkedin|registrate)($|[^a-z])/;
var LI_RATE_TEXT = /(too many requests|request denied|unusual activity|slow down|muitas solicitacoes|solicitacoes em excesso|atividade incomum|demasiadas solicitudes|actividad inusual|acesso negado|acceso denegado)/;
var LI_NOTFOUND_TEXT = /(this page doesn.t exist|page not found|this page is not available|esta pagina nao existe|pagina nao encontrada|esta pagina nao esta disponivel|esta pagina no existe|pagina no encontrada)/;
var LI_MEMBER_PLACEHOLDER = /^(linkedin member|membro do linkedin|miembro de linkedin|usuario do linkedin|usuario de linkedin)$/;
var LI_LIMITED_TEXT = /(this profile is (private|not available)|profile is private|perfil (e|esta) (privado|restrito)|este perfil (e|es|esta) privado|perfil privado)/;
// A pack policy, not a figure LinkedIn gave: how long to wait after a rate limit.
var LI_RATE_RETRY_MS = 600000;

function liHasSignInForm(rootEl) {
    return !!liFind(rootEl, function (el) {
        if (liTag(el) !== "INPUT") return false;
        var n = liAttr(el, "name");
        return n === "session_key" || n === "session_password";
    });
}
// info: {path, title, rootEl, tokens, name}
function liDetectState(info) {
    if (LI_AUTH_PATH.test(info.path)) {
        return {state: "auth_required", reason: /checkpoint|uas\//i.test(info.path) ? "security checkpoint" : "sign-in wall"};
    }
    var title = liFold(info.title);
    var firstHeading = "";
    for (var i = 0; i < info.tokens.length; i++) if (info.tokens[i].t === "h") { firstHeading = liFold(info.tokens[i].text); break; }
    if (LI_RATE_TEXT.test(title) || LI_RATE_TEXT.test(firstHeading)) return {state: "rate_limited", reason: "the site answered with a rate-limit page", retry_after_ms: LI_RATE_RETRY_MS};
    if (LI_NOTFOUND_TEXT.test(title) || LI_NOTFOUND_TEXT.test(firstHeading)) return {state: "not_found", reason: "the page does not exist"};
    if (liHasSignInForm(info.rootEl)) return {state: "auth_required", reason: "a sign-in form is on the page"};
    if (!info.name && (LI_AUTH_TEXT.test(title) || LI_AUTH_TEXT.test(firstHeading))) return {state: "auth_required", reason: "sign-in wall"};
    if (info.name && LI_MEMBER_PLACEHOLDER.test(liFold(info.name))) return {state: "limited", reason: "the viewer sees a LinkedIn Member placeholder, not the person"};
    for (var j = 0; j < info.tokens.length; j++) {
        if (info.tokens[j].t === "x" && info.tokens[j].text.length < 160 && LI_LIMITED_TEXT.test(liFold(info.tokens[j].text))) {
            return {state: "limited", reason: "the page says the profile is private"};
        }
    }
    return {state: "ok"};
}
