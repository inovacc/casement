import { describe, expect, it } from "vitest";
import { completeApp, pickTarget, SITES, siteAddress, type AppRow } from "./sites";

const apps: AppRow[] = [
  { id: "browser", name: "Browser" },
  { id: "instagram", name: "Instagram" },
  { id: "linkedin", name: "LinkedIn" },
  { id: "gmail", name: "Gmail" },
  { id: "jobs", name: "Job Search" },
  { id: "reclame-aqui", name: "Reclame Aqui" },
  { id: "youtube", name: "YouTube" },
  { id: "google", name: "Google" },
];
const site = (name: string) => SITES.find((s) => s.name === name)!;

describe("site addresses", () => {
  it("opens the home with no words, and with only spaces", () => {
    expect(siteAddress(site("youtube"), "")).toBe("https://www.youtube.com/");
    expect(siteAddress(site("youtube"), "   ")).toBe("https://www.youtube.com/");
  });

  it("opens the site's search with the words encoded and their spaces joined", () => {
    expect(siteAddress(site("youtube"), "casement  tauri")).toBe("https://www.youtube.com/results?search_query=casement%20tauri");
    expect(siteAddress(site("google"), "a&b=c #d")).toBe("https://www.google.com/search?q=a%26b%3Dc%20%23d");
    expect(siteAddress(site("gmail"), "from:b3 vaga")).toBe("https://mail.google.com/mail/u/0/#search/from%3Ab3%20vaga");
  });

  it("makes a board's slug from the words: lower case, no accents, one dash between words, none at the ends", () => {
    expect(siteAddress(site("vagas"), "Engenheiro de Software Sênior")).toBe("https://www.vagas.com.br/vagas-de-engenheiro-de-software-senior");
    expect(siteAddress(site("bumeran"), "  Go / Rust  ")).toBe("https://www.bumeran.com.ar/empleos-busqueda-go-rust.html");
    expect(siteAddress(site("indeed"), "rust remoto")).toBe("https://br.indeed.com/jobs?q=rust%20remoto");
    expect(siteAddress(site("vagas"), "")).toBe("https://www.vagas.com.br/");
    expect(siteAddress(site("catho"), "Desenvolvedor Sênior")).toBe("https://www.catho.com.br/vagas/desenvolvedor-senior/");
    expect(siteAddress(site("infojobs"), "desenvolvedor rust")).toBe("https://www.infojobs.com.br/empregos.aspx?palabra=desenvolvedor%20rust");
  });

  it("gives every site a distinct name", () => {
    const names = SITES.flatMap((s) => [s.name, ...s.aliases]);
    expect(new Set(names).size).toBe(names.length);
  });
});

describe("/app <name> [words]", () => {
  it("opens a site in its own app: alone at the app's start, with words at the site's search", () => {
    expect(pickTarget("YouTube", apps)).toEqual({ app: "youtube", label: "YouTube", address: undefined, words: "" });
    expect(pickTarget("yt casement tauri", apps)).toEqual({ app: "youtube", label: "YouTube", address: "https://www.youtube.com/results?search_query=casement%20tauri", words: "casement tauri" });
    expect(pickTarget("search lumi", apps)).toEqual({ app: "google", label: "Google", address: "https://www.google.com/search?q=lumi", words: "lumi" });
  });

  it("opens an app alone with no address, and its site's search with words", () => {
    expect(pickTarget("gmail", apps)).toEqual({ app: "gmail", label: "Gmail", address: undefined, words: "" });
    expect(pickTarget("LinkedIn rust", apps)).toEqual({ app: "linkedin", label: "LinkedIn", address: "https://www.linkedin.com/search/results/all/?keywords=rust", words: "rust" });
  });

  it("takes a name of two words, an address after an app with no search, and refuses other words there", () => {
    expect(pickTarget("job search", apps)).toEqual({ app: "jobs", label: "Job Search", words: "" });
    expect(pickTarget("Browser https://example.org/", apps)).toEqual({ app: "browser", label: "Browser", address: "https://example.org/", words: "" });
    expect(pickTarget("Reclame Aqui picpay", apps)).toBe("Reclame Aqui has no search Casement knows. Use /app Reclame Aqui <address>.");
  });

  it("opens an address given after a site with a search, and searches words that only look like a host", () => {
    expect(pickTarget("catho https://www.catho.com.br/vagas/desenvolvedor/", apps)).toEqual({ app: "catho", label: "Catho", address: "https://www.catho.com.br/vagas/desenvolvedor/", words: "" });
    expect(pickTarget("google node.js", apps)).toEqual({ app: "google", label: "Google", address: "https://www.google.com/search?q=node.js", words: "node.js" });
    expect(pickTarget("catho https://a.b c", apps)).toEqual({ app: "catho", label: "Catho", address: "https://www.catho.com.br/vagas/https-a-b-c/", words: "https://a.b c" });
  });

  it("refuses a name it does not know, and one that only starts like a known one", () => {
    expect(pickTarget("tiktok", apps)).toMatch(/couldn't find “tiktok”/);
    expect(pickTarget("gmailx", apps)).toMatch(/couldn't find/);
  });

  it("completes by prefix over the apps", () => {
    expect(completeApp("", apps)).toEqual(["Browser", "Instagram", "LinkedIn", "Gmail", "Job Search", "Reclame Aqui", "YouTube", "Google"]);
    expect(completeApp("g", apps)).toEqual(["Gmail", "Google"]);
    expect(completeApp("you", apps)).toEqual(["YouTube"]);
    expect(completeApp("zz", apps)).toEqual([]);
  });
});
