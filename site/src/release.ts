// The newest version of Maximus with files to download, as GitHub lists it when the site is built.
// release.yml builds the site again once a new version has its files.
import fs from 'node:fs';
import { REPO } from './engine';

const SYSTEMS = [
  { id: 'macos', name: 'macOS', file: 'maximus-macos-arm64.tar.gz', needs: 'For Macs with an Apple chip, M1 or later, and macOS 13 or later.',
    start: 'Open the file, and drag Maximus into your Applications. macOS blocks it the first time, because Apple hasn’t checked it. Try to open it, then choose Open Anyway in System Settings > Privacy & Security.' },
  { id: 'windows', name: 'Windows', file: 'maximus-windows-x64.zip', needs: 'For 64-bit PCs with an Intel or AMD processor.',
    start: 'Unpack the whole folder and start maximus.exe in it. Windows may say that it protected your PC, because the program isn’t signed. Choose More info, then Run anyway.' },
  { id: 'linux', name: 'Linux', file: 'maximus-linux-x64.tar.gz', needs: 'For 64-bit PCs with an Intel or AMD processor, and Ubuntu 22.04 or later, or another system with glibc 2.35 or later.',
    start: 'Unpack the whole folder and start maximus in it. It needs libasound2 and libudev1, which most desktops come with.' },
];

interface Release { tag_name: string; draft: boolean; prerelease: boolean; published_at: string; assets: { name: string; size: number; browser_download_url: string }[] }

async function releases(): Promise<Release[]> {
  // For the tests, which have no release of their own.
  if (process.env.RELEASES_FILE) return JSON.parse(fs.readFileSync(process.env.RELEASES_FILE, 'utf8'));
  const token = process.env.RELEASES_TOKEN;
  const answer = await fetch(REPO.replace('github.com', 'api.github.com/repos') + '/releases?per_page=100', {
    headers: { accept: 'application/vnd.github+json', ...(token && { authorization: `Bearer ${token}` }) },
  });
  // Fails the build, because a page without the downloads would replace the one that has them.
  if (!answer.ok) throw new Error(`GitHub doesn't list the releases: ${answer.status}`);
  return answer.json();
}

// The list also has releases that only hold models or a demo. Their names don't begin with a version.
const isOurs = (name: string) => SYSTEMS.some(({ file }) => file === name);
const newest = (await releases()).find((r) => /^v\d/.test(r.tag_name) && !r.draft && !r.prerelease && r.assets.some(({ name }) => isOurs(name)));

export const VERSION = newest && { name: newest.tag_name.slice(1), notes: `${REPO}/releases/tag/${newest.tag_name}`,
  date: new Date(newest.published_at).toLocaleDateString('en-GB', { day: 'numeric', month: 'long', year: 'numeric', timeZone: 'UTC' }) };
export const DOWNLOADS = SYSTEMS.map((system) => {
  const found = newest?.assets.find(({ name }) => name === system.file);
  return { ...system, href: found?.browser_download_url, size: found && `${Math.round(found.size / 1e6)} MB` };
});
