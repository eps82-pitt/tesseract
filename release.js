// Publishes a new version that installed copies pick up by themselves: npm run release
// npm run dist only builds the installer. npm run connector builds the phone add-on, which the app downloads when needed.
'use strict'
const { execFileSync, execSync } = require('node:child_process')
const { createHash } = require('node:crypto')
const { copyFileSync, mkdirSync, readFileSync, readdirSync, writeFileSync } = require('node:fs')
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

const addOn = 'dist/tesseract-phone.exe'
const pinned = () => JSON.parse(readFileSync('connector/connector.json', 'utf8'))
const hash = file => createHash('sha256').update(readFileSync(file)).digest('hex')

// Builds the phone add-on. A changed one gets a new release, because older versions of the app need the old one.
function connector () {
  const go = (...args) => execFileSync(process.env.GO || 'go', args, { cwd: 'connector', encoding: 'utf8', env: { ...process.env, CGO_ENABLED: '0', GOOS: 'windows', GOARCH: 'amd64' } })
  mkdirSync('dist', { recursive: true })
  go('build', '-trimpath', '-ldflags', '-s -w', '-o', '../' + addOn, '.')
  // The licenses of what is inside have to come with it.
  const inside = go('list', '-deps', '-f', '{{with .Module}}{{if not .Main}}{{.Path}}|{{.Dir}}{{end}}{{end}}', '.').trim().split(/\r?\n/)
  const licenses = [...new Set(['Go|' + go('env', 'GOROOT').trim(), ...inside])].map(line => {
    const [name, dir] = line.split('|')
    const files = readdirSync(dir, { withFileTypes: true }).filter(file => file.isFile() && /^(licen[cs]e|copying|notice)/i.test(file.name))
    if (!files.length) throw Error('No license found for ' + name)
    return [name, ...files.map(file => readFileSync(dir + '/' + file.name, 'utf8'))].join('\n\n')
  })
  writeFileSync('dist/tesseract-phone-licenses.txt', licenses.join('\n\n' + '-'.repeat(80) + '\n\n'))
  const old = pinned()
  if (old.sha256 === hash(addOn)) return
  const number = Number(old.release.split('-')[1]) + (published(old.release) ? 1 : 0)
  writeFileSync('connector/connector.json', JSON.stringify({ release: 'connector-' + number, sha256: hash(addOn) }, null, 2) + '\n')
}
// The hash of the add-on people can download, if it is there.
function published (tag) {
  if (!git('ls-remote', '--tags', 'origin', 'refs/tags/' + tag)) return
  const { assets } = JSON.parse(execFileSync('gh', ['release', 'view', tag, '--json', 'assets'], { encoding: 'utf8' }))
  const file = assets.find(file => file.name === 'tesseract-phone.exe')
  if (!file) throw Error(`The release ${tag} has no add-on. Delete it with its tag first.`)
  return file.digest
}

function release () {
  if (git('status', '--porcelain')) throw Error('Commit your changes first.')
  if (git('branch', '--show-current') !== 'main') throw Error('Switch to main first.')
  const { release: tag, sha256 } = pinned()
  const there = published(tag), newAddOn = !there
  if (there && there !== 'sha256:' + sha256) throw Error(`The release ${tag} has another add-on than this version expects.`)
  if (newAddOn && hash(addOn) !== sha256) throw Error('Run "npm run connector" first.')
  show('npm test')
  // The first run publishes the version as it is. After that each run moves it up by one.
  if (git('tag', '--list', 'v' + version())) show('npm version patch -m "Version %s"')
  const v = version()
  if (!git('tag', '--list', 'v' + v)) git('tag', '-a', 'v' + v, '-m', 'Version ' + v)
  dist()
  show('git push --follow-tags')
  // Before the app that downloads it, and never as the latest release, which is where installed copies look for updates.
  if (newAddOn) show(`gh release create ${tag} ${addOn} dist/tesseract-phone-licenses.txt --target main --latest=false --title "Phone access add-on ${tag.split('-')[1]}" --notes "Tesseract downloads this by itself when phone access is turned on."`)
  show(`gh release create v${v} "dist/Tesseract-Setup-${v}.exe" --verify-tag --title "Tesseract ${v}" --generate-notes`)
}

const step = process.argv[2]
if (step === 'version') sync()
else if (step === 'dist') dist()
else if (step === 'connector') connector()
else release()
