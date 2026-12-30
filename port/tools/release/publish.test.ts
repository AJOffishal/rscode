import { expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { notes, packagesVersion, shipped } from './publish.ts';

const url = 'https://github.com/owner/rscode/releases/download/v1.151.0.7';
const windows = ['RSCode-1.151.0.7-win32-x64.zip', 'RSCodeSystemSetup-x64-1.151.0.7.exe', 'RSCodeUserSetup-x64-1.151.0.7.exe', 'win32-x64-user.json', 'win32-x64.json'];

test('the notes link the packages the release has and leave out the systems it has none for', () => {
	const text = notes('Before\n\n{{downloads}}\n\nAfter', [...windows, 'RSCode-1.151.0.7-linux-arm64.deb', 'RSCode-1.151.0.7-linux-arm64.AppImage.zsync'], url);
	expect(text).toBe([
		'Before',
		'',
		'| System | Download |',
		'| --- | --- |',
		`| Windows 10 and 11 | [**Installer**](${url}/RSCodeUserSetup-x64-1.151.0.7.exe) · [Installer for all users](${url}/RSCodeSystemSetup-x64-1.151.0.7.exe) · [ZIP, without an installer](${url}/RSCode-1.151.0.7-win32-x64.zip) |`,
		`| Linux ARM64 | [DEB (Debian, Ubuntu)](${url}/RSCode-1.151.0.7-linux-arm64.deb) |`,
		'',
		'After',
	].join('\n'));
});

test('every package the builds make has a link', () => {
	const packages = [...windows.slice(0, 3)];
	for (const arch of ['x64', 'arm64']) {
		packages.push(...['AppImage', 'deb', 'rpm', 'pacman', 'flatpak', 'snap', 'tar.gz'].map(format => `RSCode-1.151.0.7-linux-${arch}.${format}`));
		packages.push(...['dmg', 'zip'].map(format => `RSCode-1.151.0.7-darwin-${arch}.${format}`));
	}
	const template = readFileSync(new URL('../../../.github/FORK_RELEASE.md', import.meta.url), 'utf8');
	const links = [...notes(template, packages, url).matchAll(/\]\((\S+)\)/g)].map(match => match[1]).filter(link => link.startsWith(url));
	expect(links.sort()).toEqual(packages.map(name => `${url}/${name}`).sort());
});

test('pre-release feeds and macOS feeds stay off the release', () => {
	const feeds = ['darwin-arm64.json', 'linux-x64.json', 'linux-x64-prerelease.json', 'win32-x64-user.json', 'win32-x64-user-prerelease.json'];
	expect(feeds.filter(shipped)).toEqual(['linux-x64.json', 'win32-x64-user.json']);
	expect(windows.filter(shipped)).toEqual(windows);
});

test('the packages must be of one version', () => {
	expect(packagesVersion(windows)).toBe('1.151.0.7');
	expect(() => packagesVersion([...windows, 'RSCode-1.151.0.6-linux-x64.deb'])).toThrow('1.151.0.7, 1.151.0.6');
	expect(() => packagesVersion(['win32-x64.json'])).toThrow('none');
});
