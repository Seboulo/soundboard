// Le bouton télécharge directement l'installeur de la dernière version.
// Son nom change à chaque version : on le demande à GitHub.
const get = document.getElementById("get");
const meta = document.getElementById("meta");

const onPhone = /Android|iPhone|iPad|iPod/i.test(navigator.userAgent);
if (onPhone) document.getElementById("phone").hidden = false;

fetch("https://api.github.com/repos/Seboulo/soundboard/releases/latest")
  .then((r) => (r.ok ? r.json() : Promise.reject(r.status)))
  .then((release) => {
    const exe = release.assets.find((a) => a.name.endsWith("-setup.exe"));
    if (!exe) return;
    get.href = exe.browser_download_url;
    meta.textContent = `Gratuit, pour Windows 10 et 11. Version ${release.tag_name.replace(/^v/, "")}, ${Math.round(exe.size / 1e6)} Mo`;
    document.getElementById("exe").textContent = exe.name;
    // Le téléchargement part, et la page descend sur ce que Windows va afficher.
    if (!onPhone) {
      get.addEventListener("click", () => setTimeout(() => document.getElementById("alerte").scrollIntoView(), 600));
    }
  })
  .catch(() => {}); // le bouton garde son lien vers la page de la dernière version

const copy = document.getElementById("copy");
copy.addEventListener("click", async () => {
  try {
    await navigator.clipboard.writeText(location.href.split("#")[0]);
    copy.textContent = "lien copié";
  } catch {
    copy.textContent = location.href.split("#")[0];
  }
});
