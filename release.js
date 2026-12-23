// Publishes a new version that installed copies pick up by themselves: npm run release
// npm run dist only builds the installer.
'use strict'
const { execFileSync, execSync } = require('node:child_process')
const { copyFileSync, mkdirSync, readFileSync, writeFileSync } = require('node:fs')
const git = (...args) => execFileSync('git', args, { encoding: 'utf8' }).trim()
const show = command => execSync(command, { stdio: 'inherit' })
const version = () => JSON.parse(readFileSync('package.json', 'utf8')).version

// Runs inside "npm version": the app takes its version from Cargo.toml.
function sync () {
  const old = readFileSync('Cargo.toml', 'utf8')
  writeFileSync('Cargo.toml', old.replace(/^version = ".*"/m, `version = "${version()}"`))
  show('cargo update --workspace --offline')
  git('add', 'Cargo.toml', 'Cargo.lock')
}

function dist () {
  const v = version()
  if (!readFileSync('Cargo.toml', 'utf8').includes(`\nversion = "${v}"`)) throw Error('Cargo.toml has another version than package.json.')
  show('npx --yes @tauri-apps/cli@2.13.1 build')
  mkdirSync('dist', { recursive: true })
  // Installed copies look for exactly this name.
  copyFileSync(`target/release/bundle/nsis/Tesseract_${v}_x64-setup.exe`, `dist/Tesseract-Setup-${v}.exe`)
}

function release () {
  if (git('status', '--porcelain')) throw Error('Commit your changes first.')
  if (git('branch', '--show-current') !== 'main') throw Error('Switch to main first.')
  show('npm test')
  // The first run publishes the version as it is. After that each run moves it up by one.
  if (git('tag', '--list', 'v' + version())) show('npm version patch -m "Version %s"')
  const v = version()
  if (!git('tag', '--list', 'v' + v)) git('tag', '-a', 'v' + v, '-m', 'Version ' + v)
  dist()
  show('git push --follow-tags')
  show(`gh release create v${v} "dist/Tesseract-Setup-${v}.exe" --verify-tag --title "Tesseract ${v}" --generate-notes`)
}

const step = process.argv[2]
if (step === 'version') sync()
else if (step === 'dist') dist()
else release()
