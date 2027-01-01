// JB-43. Runs the journeys of src/ideTest in a real IDE, with the packaged plugin, the real Facade Framework and a fake
// CLI. `./gradlew ideTest` calls it:
//
//   node ide-test.mjs <plugin ZIP> <journeys JAR> <IDE home>...
//
// Each part gets an IDE profile, a Facade home and a project of its own under /tmp, and only the programs of its own
// run are ended. FACADE_IT_ONLY names one part, and FACADE_IT_KEEP keeps the folder of each run. What the parts told,
// with the IDE's log and pictures of failures, is in build/ide-test.
import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { hostTarget } from '../scripts/native.mjs';
import { executableBuild } from '../scripts/framework.mjs';

/** The release whose service the upgrade part starts with. */
const OLDER = '0.1.1';
/** Nothing leaves this computer, such as the error reports that a new IDE profile can send by itself. */
const LOCAL_ONLY = '(version 1)(allow default)(deny network-outbound (remote ip))(allow network-outbound (remote ip "localhost:*"))';

const [archive, journeys, ...ides] = process.argv.slice(2);
const target = hostTarget();
const fakeCli = path.resolve('../test/fakeCli.ts');
const manifest = JSON.parse(fs.readFileSync('../vscode/package.json', 'utf8'));
const builtIns = Object.keys(manifest.contributes.icons).filter(name => name.startsWith('facade-cli-')).map(name => name.slice(11));
const script = (file, text) => fs.writeFileSync(file, '#!/bin/sh\n' + text, { mode: 0o755 });
const wait = milliseconds => new Promise(done => setTimeout(done, milliseconds));

/** A shared CI runner can be several times slower than a person's computer. */
const patience = process.env.CI ? 3 : 1;

/** Puts the published programs of OLDER for this computer into [folder], after checking their checksum and signatures. */
async function download(folder) {
    const release = `https://github.com/y5ez3g/facadecode/releases/download/framework/${OLDER}/`;
    const name = `facade-framework-${target}.tar.gz`;
    const [sums, bytes] = await Promise.all(['SHA256SUMS', name].map(async file => {
        const answer = await fetch(release + file);
        assert.ok(answer.ok, `${release}${file}: HTTP ${answer.status}`);
        return Buffer.from(await answer.arrayBuffer());
    }));
    const line = createHash('sha256').update(bytes).digest('hex') + '  ' + name;
    assert.ok(sums.toString('utf8').split(/\r?\n/).includes(line), `${name} of ${OLDER} differs from its SHA256SUMS`);
    fs.writeFileSync(`${folder}/${name}`, bytes);
    const programs = ['facade', 'facade-mcp'];
    execFileSync('tar', ['-xzf', name, ...programs], { cwd: folder });
    if (process.platform === 'darwin') execFileSync('/usr/bin/codesign', ['--verify', '--strict', ...programs], { cwd: folder });
}

/** One part in one IDE, in a folder of its own. */
class Run {
    constructor(ide, part, display) {
        this.display = display;
        this.info = [ide + '/product-info.json', ide + '/Resources/product-info.json'].find(file => fs.existsSync(file));
        assert.ok(this.info, ide + ' is no IDE');
        this.ide = ide;
        this.part = part;
        const { name, version, launch } = JSON.parse(fs.readFileSync(this.info, 'utf8'));
        this.name = `${name} ${version}, ${part}`;
        this.launch = launch[0];
        this.results = path.resolve('build/ide-test', `${version}-${part}`);
        // The service's socket has a short path only below /tmp, and both sides must name the folder alike.
        this.folder = fs.realpathSync(fs.mkdtempSync('/tmp/facade-ide-'));
        this.result = this.folder + '/result.txt';
        for (const each of ['bin', 'config/options', 'home', 'plugins/journeys/lib', 'project/.idea', 'user']) this.make(each);
        execFileSync('unzip', ['-qo', archive, '-d', this.folder + '/plugins']);
        fs.copyFileSync(journeys, this.folder + '/plugins/journeys/lib/journeys.jar');
        fs.writeFileSync(this.folder + '/project/.idea/misc.xml', '<project version="4"></project>');
        fs.writeFileSync(this.folder + '/project/Notes.txt', 'An ordinary editor.\n');
        this.bundled = `${this.folder}/plugins/facade-code/bin/${target}/facade`;
        this.environment = this.home('home', 'user', '', { PATH: `${this.folder}/bin:${process.env.PATH}`, FACADE_IT_MARK: 'from the IDE' });
        // On macOS the IDE takes its environment from the login shell, which can put other folders first.
        fs.writeFileSync(this.folder + '/user/.profile', `export PATH='${this.folder}/bin':"$PATH"\n`);
    }

    make(name) {
        fs.mkdirSync(path.join(this.folder, name), { recursive: true });
    }

    /** The settings of a Facade home whose only CLI is the fake one, and the environment of its programs. */
    home(home, user, suffix, more) {
        const { folder } = this;
        for (const each of [home, user]) this.make(each);
        // While "lines" exists, the CLI first prints 200 of them. While "slow" exists, it takes three seconds to end.
        script(`${folder}/fake-cli${suffix}`, `env > '${folder}/environment${suffix}.'"$FACADE_AGENT"
[ -e '${folder}/lines' ] && seq -f 'line %03g' 1 200
if [ -e '${folder}/slow' ]; then trap 'sleep 3; exit 129' HUP; '${process.execPath}' '${fakeCli}' "$@"; exit; fi
exec '${process.execPath}' '${fakeCli}' "$@"
`);
        const clis = Object.fromEntries(builtIns.map(id => [id, { enabled: false }]));
        clis.claude = { program: `${folder}/fake-cli${suffix}`, env: {
            HOME: folder, CLAUDE_CONFIG_DIR: `${folder}/claude${suffix}`, FACADE_IT_AS: 'claude',
            FACADE_IT_RECORD: `${folder}/events${suffix}`, FACADE_IT_CLAUDE_TRANSCRIPT: '1',
        } };
        fs.writeFileSync(`${folder}/${home}/facade.json`, JSON.stringify({ clis }, null, 2));
        // Facade Framework edits ~/.ssh when a machine is removed, so HOME is temporary too.
        return { HOME: `${folder}/${user}`, SHELL: '/bin/sh', LANG: 'en_US.UTF-8', TMPDIR: os.tmpdir(),
            USER: os.userInfo().username, FACADE_HOME: `${folder}/${home}`, ...more };
    }

    facade(program, env, ...args) {
        return execFileSync(program, args, { env, encoding: 'utf8', timeout: 20000, stdio: ['ignore', 'pipe', 'pipe'] });
    }

    /** The first column of what `facade` lists, such as the names of the running agents. */
    names(env, ...args) {
        return this.facade(this.bundled, env, ...args).split('\n').slice(1).filter(Boolean).map(line => line.split(/ {2,}/)[0]);
    }

    tell(title, problem = '') {
        fs.appendFileSync(this.result, `${problem ? 'FAILED' : 'ok    '} ${title}${problem && '\n' + problem}\n`);
    }

    /** What the person would find after quitting, from outside the IDE. What was asked to stop can take a moment to end. */
    async after(title, check) {
        let problem;
        const end = Date.now() + 10000 * patience;
        do {
            await wait(500);
            // It has to stay like that.
            try { check(); await wait(1000); check(); problem = ''; } catch (error) { problem = error.message; }
        } while (problem && Date.now() < end);
        this.tell(title, problem);
    }

    /** What the IDE would show to the person as an internal error, where the plugin had a part in it. */
    errors() {
        const log = this.folder + '/log/idea.log';
        const entries = fs.existsSync(log) ? fs.readFileSync(log, 'utf8').split(/^(?=\d{4}-\d\d-\d\d \d\d:\d\d:\d\d)/m) : [];
        return entries.filter(entry => / SEVERE - /.test(entry.split('\n', 1)[0])
            && /\bfacade\.(?!ide\.)|com\.facadecode|Plugin to blame: Facade Code version/.test(entry));
    }

    told() {
        return fs.existsSync(this.result) ? fs.readFileSync(this.result, 'utf8') : '';
    }

    /** Opens the project in the IDE and waits until its journeys have quit it. */
    async open(part) {
        const { ide, folder, launch } = this;
        const beside = file => path.resolve(path.dirname(this.info), file);
        const args = [
            ...fs.readFileSync(beside(launch.vmOptionsFilePath), 'utf8').split('\n').filter(line => line.startsWith('-')),
            ...launch.additionalJvmArguments.map(option => option.replaceAll('$APP_PACKAGE/Contents', ide).replaceAll('$IDE_HOME', ide)),
            ...['config', 'system', 'plugins', 'log'].map(name => `-Didea.${name}.path=${folder}/${name}`),
            `-Didea.home.path=${ide}`, `-Duser.home=${folder}/user`, '-Didea.trust.all.projects=true', '-Didea.initially.ask.config=never',
            // This version of the user agreement counts as accepted, on a computer where nobody has used an IDE yet too.
            '-Djb.privacy.policy.text=<!--999.999-->', '-Djb.consents.confirmation.enabled=false', '-Dide.no.platform.update=true', '-Dide.no.plugins.update=true',
            '-Dide.show.tips.on.startup.default.value=false', '-Dsplash=false', '-Dapple.awt.UIElement=true',
            '-Didea.required.plugins.id=com.facadecode.jetbrains.journeys',
            `-Dfacade.it.run=${folder}`, `-Dfacade.it.part=${part}`, `-Dfacade.it.programs=${folder}/plugins/facade-code/bin`,
            `-Dfacade.it.patience=${patience}`,
            '-cp', launch.bootClassPathJarNames.map(jar => `${ide}/lib/${jar}`).join(':'), launch.mainClass, folder + '/project',
        ];
        const [command, ...first] = process.platform === 'darwin' ? ['/usr/bin/sandbox-exec', '-p', LOCAL_ONLY]
            : ['xvfb-run', '-a', '-n', String(100 + 10 * this.display), '-s', '-screen 0 1600x1000x24'];
        const log = fs.openSync(`${folder}/ide-${part}.log`, 'w');
        this.java = beside(launch.javaExecutablePath);
        const child = spawn(command, [...first, this.java, ...args], {
            env: { ...this.environment, TERM_PROGRAM: 'a terminal' }, stdio: ['ignore', log, log],
        });
        const before = this.told();
        const known = this.errors().length;
        const limits = [
            setTimeout(() => this.told() === before && this.end('java'), 90000 * patience),
            setTimeout(() => this.end('java'), 240000 * patience),
        ];
        const code = await new Promise((done, failed) => child.on('error', failed).on('exit', done));
        limits.forEach(clearTimeout);
        const told = this.told().slice(before.length);
        // Each IDE says first how many journeys it runs. One that broke off or never began has told fewer.
        const [, count] = /^(\d+) journeys$/m.exec(told) ?? [];
        const done = told.match(/^(ok|FAILED) /gm)?.length ?? 0;
        if (code !== 0 || !count || done !== Number(count))
            this.tell(`${part}: the IDE ended with ${code} after ${done} of ${count ?? 'its'} journeys`, 'See the logs');
        // The log also has what went wrong while the IDE started and quit.
        this.tell('JB-40 the IDE logged no internal error of the plugin', this.errors().slice(known).join('').slice(0, 4000));
    }

    async local() {
        const project = title => this.after(title, () => assert.deepEqual(this.names(this.environment, 'list', '--local'), ['Outside']));
        await this.open('first');
        await project("JB-31 quitting the IDE stops the project's agents and no other");
        await this.open('again');
        await project('JB-31 quitting stops the Pins that returned');
    }

    async interaction() {
        // JB-102. Give the isolated project one local commit so the IDE can start a linked worktree.
        const git = (...args) => execFileSync('git', args, { cwd: this.folder + '/project', env: this.environment });
        git('init', '-q', '-b', 'main');
        git('add', 'Notes.txt');
        git('-c', 'user.name=Facade Test', '-c', 'user.email=test@example.invalid', 'commit', '-qm', 'Add a note');
        await this.remote('interaction');
    }

    async remote(part = 'remote') {
        const { folder } = this;
        for (const each of ['bin2', 'folder2']) this.make(each);
        const env = this.home('home2', 'user2', '2', { PATH: process.env.PATH });
        // Stands in for OpenSSH between the two homes: it runs what sshd would, in the second home's own account
        // folder, and refuses while "offline" exists. It reads no SSH configuration and opens no network.
        script(folder + '/bin/ssh', `while [ $# -gt 0 ]; do
  case "$1" in
    -G) printf 'hostname devbox\\nport 22\\nuserknownhostsfile ${folder}/known_hosts\\nhashknownhosts false\\n'; exit 0 ;;
    -o|-p|-i|-E|-S|-b|-F|-l) shift 2 ;;
    --) shift; break ;;
    -*) shift ;;
    *) break ;;
  esac
done
[ "$1" = devbox ] || { echo "ssh: Could not resolve hostname $1" >&2; exit 255; }
[ ! -e '${folder}/offline' ] || { echo 'ssh: connect to host devbox port 22: Connection refused' >&2; exit 255; }
shift
echo $$ >> '${folder}/ssh.pids'
cd '${folder}/user2' || exit 255
if [ $# -eq 0 ]; then set -- /bin/sh -l; else set -- /bin/sh -c "$*"; fi
exec env -i HOME='${folder}/user2' USER=dev LOGNAME=dev SHELL=/bin/sh PATH='${folder}/bin2:/usr/bin:/bin:/usr/sbin:/sbin' SSH_CONNECTION='192.0.2.1 22222 192.0.2.2 22' "$@"
`);
        script(folder + '/bin2/curl', "echo 'The journeys download nothing' >&2\nexit 64\n");
        this.facade(this.bundled, env, 'daemon', '--install-only');
        this.facade(this.bundled, env, 'machine', 'rename', this.names(env, 'machine', 'list')[0], 'devbox');
        await this.open(part);
    }

    async upgrade() {
        this.make('older');
        await download(this.folder + '/older');
        assert.notEqual(executableBuild(this.folder + '/older/facade'), fs.readFileSync(path.join(path.dirname(this.bundled), 'VERSION'), 'utf8').trim(), 'The ZIP holds the older release');
        const older = (...args) => this.facade(this.folder + '/older/facade', this.environment, ...args);
        older('daemon', '--detach');
        older('start', '-d', '-n', 'Older', '--workdir', this.folder + '/project', 'claude');
        // The fake CLI adds a line here for each start of the first agent.
        const starts = this.folder + '/events.starts.#a1';
        for (let i = 0; i < 100 && !fs.existsSync(starts); i++) await wait(100);
        await this.open('upgrade');
        await this.after("JB-30 the agent of the older service ran on, and quitting stopped only the project's own", () => {
            assert.deepEqual(this.names(this.environment, 'list', '--local'), ['Older']);
            assert.equal(fs.readFileSync(starts, 'utf8').trim().split('\n').length, 1, 'Its CLI was started again');
        });
    }

    /** What the panel costs as the agents grow, for docs/extension/quality/performance.md. By hand only. */
    async scale() {
        await this.open('scale');
    }

    /** Ends what this run started and nothing else. Its programs lie in its folder, and its IDE names that folder. */
    end(only = '') {
        for (const line of execFileSync('ps', ['-Ao', 'pid=,command='], { encoding: 'utf8' }).split('\n')) {
            const [, pid, command] = /^\s*(\d+) (.*)$/.exec(line) ?? [];
            if (!command) continue;
            const java = command.startsWith(`${this.java} `) && command.includes(`-Dfacade.it.run=${this.folder} `);
            if (java || (!only && command.startsWith(this.folder + '/'))) try { process.kill(Number(pid)); } catch { /* It ended by itself. */ }
        }
    }

    /** Whether every journey passed. */
    async pass() {
        const from = Date.now();
        try {
            await this[this.part]();
        } catch (error) {
            fs.appendFileSync(this.result, `FAILED ${this.part}: ${error.stack}\n`);
        } finally {
            for (const home of ['home', 'home2']) {
                if (fs.existsSync(`${this.folder}/${home}/framework`))
                    spawnSync(this.bundled, ['stop', '--local'], { env: { ...this.environment, FACADE_HOME: `${this.folder}/${home}` }, timeout: 20000 });
            }
            this.end();
        }
        const told = this.told().replace(/^\d+ journeys\n/gm, '');
        const passed = !/^FAILED /m.test(told);
        fs.rmSync(this.results, { recursive: true, force: true });
        fs.mkdirSync(this.results, { recursive: true });
        const kept = fs.readdirSync(this.folder).filter(name => /^(result\.txt|ide-.*\.log|.*\.png)$/.test(name)).map(name => [name, name]);
        for (const [from, to] of passed ? [['result.txt', 'result.txt']] : [...kept, ['log/idea.log', 'idea.log']])
            if (fs.existsSync(`${this.folder}/${from}`)) fs.copyFileSync(`${this.folder}/${from}`, `${this.results}/${to}`);
        console.log(`${this.name}: ${passed ? 'passed' : 'FAILED'} in ${Math.round((Date.now() - from) / 1000)} s\n${told}`);
        if (process.env.FACADE_IT_KEEP) console.log('Kept ' + this.folder);
        else fs.rmSync(this.folder, { recursive: true, force: true });
        return passed;
    }
}

const only = process.env.FACADE_IT_ONLY;
const usual = ['local', 'remote', 'upgrade', 'interaction'];
const parts = only ? [...usual, 'scale'].filter(part => part === only) : usual;
assert.ok(parts.length, `FACADE_IT_ONLY names no part: ${only}`);
const waiting = ides.flatMap(ide => parts.map(part => [ide, part]));
let failed = 0;
// An IDE with its agents keeps several processors busy. Leave the rest to the person's own work, and measure one alone.
const together = only === 'scale' ? 1 : Math.max(1, Math.min(2, Math.floor(os.totalmem() / 1.5e10)));
await Promise.all(Array.from({ length: together }, async () => {
    for (let next; (next = waiting.shift());) if (!await new Run(...next, waiting.length).pass()) failed++;
}));
process.exitCode = failed ? 1 : 0;
