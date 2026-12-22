// Publishes a new version that installed copies pick up by themselves: npm run release
'use strict'
const { execFileSync, execSync } = require('node:child_process')
const { readFileSync } = require('node:fs')
const git = (...args) => execFileSync('git', args, { encoding: 'utf8' }).trim()
const show = command => execSync(command, { stdio: 'inherit' })

if (git('status', '--porcelain')) throw Error('Commit your changes first.')
if (git('branch', '--show-current') !== 'main') throw Error('Switch to main first.')
show('node --test --test-reporter=dot')
// The first run publishes the version as it is. After that each run moves it up by one.
if (git('tag', '--list', 'v' + require('./package.json').version)) show('npm version patch -m "Version %s"')
const { version } = JSON.parse(readFileSync('package.json', 'utf8'))
if (!git('tag', '--list', 'v' + version)) git('tag', '-a', 'v' + version, '-m', 'Version ' + version)
show('npm run dist')
show('git push --follow-tags')
show(`gh release create v${version} "dist/Tesseract-Setup-${version}.exe" --verify-tag --title "Tesseract ${version}" --generate-notes`)
