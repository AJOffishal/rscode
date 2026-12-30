#!/usr/bin/env bun
// Puts a folder's packages on the GitHub release of their version (tag v<display version>) and writes its notes: the text
// of .github/FORK_RELEASE.md with links to the packages the release has so far. It creates the release when there is none
// and replaces files of the same name, so every system's job of .github/workflows/release.yml can run it, in any order
// and again:
//   GH_REPO=<owner>/<name> GH_TOKEN=... GITHUB_SHA=<commit to tag> bun port/tools/release/publish.ts <folder>
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

const template = join(import.meta.dir, '../../../.github/FORK_RELEASE.md');

const linux = (arch: string): [string, string][] => [
	['AppImage', `-linux-${arch}.AppImage`],
	['DEB (Debian, Ubuntu)', `-linux-${arch}.deb`],
	['RPM (Fedora)', `-linux-${arch}.rpm`],
	['Pacman (Arch)', `-linux-${arch}.pacman`],
	['Flatpak', `-linux-${arch}.flatpak`],
	['Snap', `-linux-${arch}.snap`],
	['tar.gz', `-linux-${arch}.tar.gz`],
];
const mac = (arch: string): [string, string][] => [['DMG', `-darwin-${arch}.dmg`], ['ZIP', `-darwin-${arch}.zip`]];
// System -> [link text, the file name without `RSCode` and the version].
const systems: [string, [string, string][]][] = [
	['Windows 10 and 11', [['**Installer**', 'UserSetup-x64-.exe'], ['Installer for all users', 'SystemSetup-x64-.exe'], ['ZIP, without an installer', '-win32-x64.zip']]],
	['Mac with an Apple chip (M1 or newer)', mac('arm64')],
	['Mac with an Intel chip', mac('x64')],
	['Linux x64', linux('x64')],
	['Linux ARM64', linux('arm64')],
];

// The files of a build that go on the release. Not the pre-release feeds, which belong on a release of their own, and no
// macOS feed: an app signed ad hoc cannot replace itself (app/src/update/install.rs compares the Team IDs).
export function shipped(name: string) {
	return /^RSCode.*\d/.test(name) || /^(linux|win32)-.*\.json$/.test(name) && !name.endsWith('-prerelease.json');
}

// The one display version in the names of the packages.
export function packagesVersion(names: string[]) {
	const versions = new Set(names.map(name => name.match(/^RSCode\D*(?:x64-)?(\d+(?:\.\d+){3})/)?.[1]).filter(Boolean));
	if (versions.size !== 1) {
		throw new Error(`expected packages of one version, found ${[...versions].join(', ') || 'none'}`);
	}
	return [...versions][0]!;
}

// The notes for a release with the files `names`, which are under `url`.
export function notes(text: string, names: string[], url: string) {
	const version = packagesVersion(names);
	const rows = systems.map(([system, files]) => {
		const links = files.map(([label, rest]) => {
			const name = rest.startsWith('-') ? `RSCode-${version}${rest}` : `RSCode${rest.replace('-.', `-${version}.`)}`;
			return names.includes(name) ? `[${label}](${url}/${name})` : '';
		}).filter(Boolean);
		return links.length ? `| ${system} | ${links.join(' · ')} |` : '';
	});
	return text.replace('{{downloads}}', () => ['| System | Download |', '| --- | --- |', ...rows.filter(Boolean)].join('\n'));
}

if (import.meta.main) {
	const folder = process.argv[2];
	const files = readdirSync(folder).filter(shipped);
	const version = packagesVersion(files);
	const tag = `v${version}`;
	const url = `https://github.com/${process.env.GH_REPO}/releases/download/${tag}`;
	const text = readFileSync(template, 'utf8');
	if ((await Bun.$`gh release view ${tag}`.quiet().nothrow()).exitCode !== 0) {
		// Another system's job may create it at the same moment: the upload fails when there is still no release.
		await Bun.$`gh release create ${tag} --target ${process.env.GITHUB_SHA} --title ${`RSCode ${version}`} --notes ${notes(text, files, url)} --latest`.nothrow();
	}
	await Bun.$`gh release upload ${tag} --clobber ${files.map(file => join(folder, file))}`;
	// Again when another job added files meanwhile: the last notes written name them all.
	for (let listed = ''; ;) {
		const names = (await Bun.$`gh release view ${tag} --json assets --jq .assets[].name`.text()).split('\n').filter(Boolean);
		if (names.join() === listed) {
			break;
		}
		listed = names.join();
		await Bun.$`gh release edit ${tag} --notes ${notes(text, names, url)}`;
	}
}
