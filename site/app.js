// Client-side interactivity for ytm-cord:
// 1. Discord Command & Signal-Chain Pipeline Simulator
// 2. Client-Side OAuth2 Discord Invite Link Generator

const COMMAND_DATA = {
  play: {
    invocation: '/play query: daft punk around the world',
    statusTag: 'Track active in General VC',
    telemetry: 'VISIONOS itag 251 (Opus) · 48 kHz stereo',
    author: 'Now Playing',
    title: 'Around the World',
    url: 'https://music.youtube.com/watch?v=K0HSD_i2DvA',
    fields: [
      { k: 'Artist', v: 'Daft Punk' },
      { k: 'Duration', v: '7:09' },
      { k: 'Album', v: 'Homework' },
    ],
    footer: 'Requested by @alex · Lazy YtmCompose stream active',
  },
  search: {
    invocation: '/search query: midnight city',
    statusTag: 'Awaiting interactive selection (60s)',
    telemetry: 'WEB_REMIX search_songs · top 5 results',
    author: 'ytm-cord Search',
    title: 'Search results for "midnight city"',
    results: [
      { title: 'Midnight City', artist: 'M83', duration: '4:03', album: "Hurry Up, We're Dreaming" },
      { title: 'Midnight City (Eric Prydz Remix)', artist: 'M83', duration: '6:01', album: 'Midnight City' },
      { title: 'Wait', artist: 'M83', duration: '5:43', album: "Hurry Up, We're Dreaming" },
      { title: 'Reunion', artist: 'M83', duration: '3:55', album: "Hurry Up, We're Dreaming" },
      { title: 'Steve McQueen', artist: 'M83', duration: '3:48', album: "Hurry Up, We're Dreaming" },
    ],
    footer: 'Select a track within 60 seconds to play or enqueue it.',
  },
  queue: {
    invocation: '/queue page: 1',
    statusTag: '3 tracks queued · Loop: Queue',
    telemetry: 'GuildState VecDeque · 0 expired URLs',
    author: 'Guild Queue',
    title: 'Playback Queue',
    nowPlaying: 'Around the World — Daft Punk (7:09) · @alex',
    upNext: [
      '1. Midnight City — M83 (4:03) · @maya',
      '2. Genesis — Justice (3:54) · @alex',
      '3. Nightcall — Kavinsky (4:18) · @sam',
    ],
    footer: 'Page 1/1 · 3 queued · Loop: Queue · Radio: On · Volume: 100%',
  },
  nowplaying: {
    invocation: '/nowplaying',
    statusTag: 'Playing via Songbird + davey E2EE',
    telemetry: 'RawAdapter 48 kHz PCM · 4 range workers',
    author: 'Now Playing',
    title: 'Midnight City',
    progress: '▬▬▬▬▬▬🔘───────── `1:42` / `4:03`',
    fields: [
      { k: 'Artist', v: 'M83' },
      { k: 'Requested by', v: '@maya' },
      { k: 'Album', v: "Hurry Up, We're Dreaming" },
    ],
    footer: 'Loop: Off · Radio: On · Elapsed: 1:42',
  },
  radio: {
    invocation: '/radio enabled: true',
    statusTag: 'Autoplay radio active on queue end',
    telemetry: 'ytm::radio seed · continuous queue',
    author: 'Autoplay Radio',
    title: 'Autoplay radio is now enabled',
    desc: 'When GuildState::queue empties after the active track finishes, ytm-engine fetches related YouTube Music tracks via ytm::radio.',
    radioTrack: 'Nightcall — Kavinsky (4:18)',
    footer: 'Idle disconnect timer (300s) starts only if radio is off.',
  },
};

function initSimulator() {
  const buttons = [...document.querySelectorAll('.sim-cmd')];
  const output = document.getElementById('sim-discord-output');
  const statusTag = document.getElementById('sim-status-tag');
  const telemetry = document.getElementById('sim-telemetry');
  const stages = [...document.querySelectorAll('#pipeline-steps .pipe-step')];
  if (!buttons.length || !output) return;

  let radioEnabled = true;
  let stageTimer = null;
  const reducedMotion = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches;

  function animatePipeline() {
    if (stageTimer) clearInterval(stageTimer);
    if (reducedMotion()) {
      stages.forEach((s) => {
        s.classList.remove('is-active');
        s.classList.add('is-done');
      });
      return;
    }
    let idx = 0;
    stages.forEach((s) => s.classList.remove('is-active', 'is-done'));
    const step = () => {
      stages.forEach((s, i) => {
        s.classList.toggle('is-active', i === idx);
        s.classList.toggle('is-done', i < idx);
      });
      idx += 1;
      if (idx > stages.length) {
        clearInterval(stageTimer);
        stageTimer = null;
        stages.forEach((s) => {
          s.classList.remove('is-active');
          s.classList.add('is-done');
        });
      }
    };
    step();
    stageTimer = setInterval(step, 170);
  }

  function renderCommand(cmdKey, pickedTrack) {
    const data = COMMAND_DATA[cmdKey];
    if (!data) return;

    statusTag.textContent = data.statusTag;
    telemetry.textContent = data.telemetry;
    output.replaceChildren();

    const invoke = document.createElement('div');
    invoke.className = 'disc-invoke';
    const user = document.createElement('span');
    user.className = 'disc-invoke__user';
    user.textContent = '@alex';
    const used = document.createElement('span');
    used.textContent = 'used';
    const cmdSpan = document.createElement('span');
    cmdSpan.className = 'disc-invoke__cmd';
    cmdSpan.textContent = data.invocation;
    invoke.append(user, used, cmdSpan);

    const msg = document.createElement('div');
    msg.className = 'disc-msg';

    const botHead = document.createElement('div');
    botHead.className = 'disc-bot-head';
    const botName = document.createElement('span');
    botName.className = 'disc-bot-name';
    botName.textContent = 'ytm-cord';
    const appTag = document.createElement('span');
    appTag.className = 'disc-app-tag';
    appTag.textContent = 'APP';
    botHead.append(botName, appTag);

    const embed = document.createElement('div');
    embed.className = 'disc-embed';

    if (cmdKey === 'search' && pickedTrack) {
      const auth = document.createElement('div');
      auth.className = 'disc-embed__author';
      auth.textContent = 'Now Playing';
      const title = document.createElement('div');
      title.className = 'disc-embed__title';
      title.textContent = pickedTrack.title;
      const fields = document.createElement('div');
      fields.className = 'disc-fields';
      [
        { k: 'Artist', v: pickedTrack.artist },
        { k: 'Duration', v: pickedTrack.duration },
        { k: 'Album', v: pickedTrack.album },
      ].forEach((f) => {
        const box = document.createElement('div');
        box.className = 'disc-field';
        const k = document.createElement('span');
        k.className = 'disc-field__k';
        k.textContent = f.k;
        const v = document.createElement('span');
        v.className = 'disc-field__v';
        v.textContent = f.v;
        box.append(k, v);
        fields.append(box);
      });
      const foot = document.createElement('div');
      foot.className = 'disc-embed__footer';
      foot.textContent = 'Selected from /search menu · Stream active in General VC';
      embed.append(auth, title, fields, foot);
      statusTag.textContent = `Playing ${pickedTrack.title} in General VC`;
    } else if (cmdKey === 'search') {
      const auth = document.createElement('div');
      auth.className = 'disc-embed__author';
      auth.textContent = data.author;
      const title = document.createElement('div');
      title.className = 'disc-embed__title';
      title.textContent = data.title;
      const list = document.createElement('div');
      list.className = 'disc-interactive-list';
      data.results.forEach((item, idx) => {
        const pick = document.createElement('button');
        pick.type = 'button';
        pick.className = 'disc-pick-btn';
        const left = document.createElement('span');
        left.textContent = `${idx + 1}. ${item.title} — ${item.artist}`;
        const right = document.createElement('span');
        right.textContent = item.duration;
        pick.append(left, right);
        pick.addEventListener('click', () => {
          animatePipeline();
          renderCommand('search', item);
        });
        list.append(pick);
      });
      const foot = document.createElement('div');
      foot.className = 'disc-embed__footer';
      foot.textContent = data.footer;
      embed.append(auth, title, list, foot);
    } else if (cmdKey === 'queue') {
      const auth = document.createElement('div');
      auth.className = 'disc-embed__author';
      auth.textContent = data.author;
      const title = document.createElement('div');
      title.className = 'disc-embed__title';
      title.textContent = data.title;
      const now = document.createElement('div');
      now.className = 'disc-embed__desc';
      now.textContent = `Now Playing: ${data.nowPlaying}`;
      const list = document.createElement('div');
      list.className = 'disc-embed__desc';
      data.upNext.forEach((line) => {
        const row = document.createElement('div');
        row.textContent = line;
        list.append(row);
      });
      const foot = document.createElement('div');
      foot.className = 'disc-embed__footer';
      foot.textContent = data.footer;
      embed.append(auth, title, now, list, foot);
    } else if (cmdKey === 'radio') {
      const auth = document.createElement('div');
      auth.className = 'disc-embed__author';
      auth.textContent = data.author;
      const title = document.createElement('div');
      title.className = 'disc-embed__title';
      title.textContent = radioEnabled ? 'Autoplay radio is now enabled' : 'Autoplay radio is now disabled';
      const desc = document.createElement('div');
      desc.className = 'disc-embed__desc';
      desc.textContent = data.desc;
      const bar = document.createElement('div');
      bar.className = 'disc-radio-bar';
      const nextText = document.createElement('span');
      nextText.className = 't-small';
      nextText.textContent = radioEnabled ? `Next radio seed: ${data.radioTrack}` : 'Queue stops after current track';
      const toggle = document.createElement('button');
      toggle.type = 'button';
      toggle.className = 'btn btn--secondary';
      toggle.textContent = radioEnabled ? 'Disable radio' : 'Enable radio';
      toggle.addEventListener('click', () => {
        radioEnabled = !radioEnabled;
        animatePipeline();
        renderCommand('radio');
      });
      bar.append(nextText, toggle);
      const foot = document.createElement('div');
      foot.className = 'disc-embed__footer';
      foot.textContent = data.footer;
      embed.append(auth, title, desc, bar, foot);
    } else {
      const auth = document.createElement('div');
      auth.className = 'disc-embed__author';
      auth.textContent = data.author;
      const title = document.createElement('div');
      title.className = 'disc-embed__title';
      title.textContent = data.title;
      embed.append(auth, title);
      if (data.progress) {
        const prog = document.createElement('div');
        prog.className = 'disc-progress';
        prog.textContent = data.progress;
        embed.append(prog);
      }
      const fields = document.createElement('div');
      fields.className = 'disc-fields';
      data.fields.forEach((f) => {
        const box = document.createElement('div');
        box.className = 'disc-field';
        const k = document.createElement('span');
        k.className = 'disc-field__k';
        k.textContent = f.k;
        const v = document.createElement('span');
        v.className = 'disc-field__v';
        v.textContent = f.v;
        box.append(k, v);
        fields.append(box);
      });
      const foot = document.createElement('div');
      foot.className = 'disc-embed__footer';
      foot.textContent = data.footer;
      embed.append(fields, foot);
    }

    msg.append(botHead, embed);
    output.append(invoke, msg);
  }

  buttons.forEach((btn) => {
    btn.addEventListener('click', () => {
      buttons.forEach((b) => b.setAttribute('aria-selected', String(b === btn)));
      animatePipeline();
      renderCommand(btn.dataset.cmd);
    });
  });

  renderCommand('play');
}

function initInviteBuilder() {
  const input = document.getElementById('app-id-input');
  const sampleBtn = document.getElementById('app-id-sample');
  const embedCheck = document.getElementById('perm-embeds');
  const urlBox = document.getElementById('invite-url-box');
  const openLink = document.getElementById('open-invite-link');
  const copyBtn = document.getElementById('copy-invite-btn');
  const hint = document.getElementById('app-id-hint');
  if (!input || !urlBox || !openLink || !copyBtn) return;

  // Base permissions: Connect (1048576) + Speak (2097152) + Send Messages (2048) = 3147776
  // Optional rich embeds: + View Channels (1024) + Embed Links (16384) = 3165184
  const BASE_PERMS = 3147776;
  const EMBED_EXTRA = 1024 + 16384;
  const SAMPLE_ID = '1340928174650912768';
  let copyTimeout = null;

  function update() {
    const clean = input.value.replace(/\D+/g, '');
    if (clean !== input.value) input.value = clean;
    const valid = /^\d{17,20}$/.test(clean);
    const perms = embedCheck && embedCheck.checked ? BASE_PERMS + EMBED_EXTRA : BASE_PERMS;

    if (!valid) {
      input.setAttribute('aria-invalid', 'true');
      hint.textContent = 'Type a valid 17 to 20 digit numeric Discord Application ID.';
      urlBox.textContent = 'Enter a valid numeric Application ID above to build the OAuth2 URL.';
      openLink.removeAttribute('href');
      openLink.setAttribute('aria-disabled', 'true');
      copyBtn.disabled = true;
      return;
    }

    input.removeAttribute('aria-invalid');
    hint.textContent = 'Valid Discord snowflake format. Generated locally in your browser.';
    const url = `https://discord.com/oauth2/authorize?client_id=${clean}&permissions=${perms}&integration_type=0&scope=bot+applications.commands`;
    urlBox.textContent = url;
    openLink.href = url;
    openLink.removeAttribute('aria-disabled');
    copyBtn.disabled = false;
  }

  input.addEventListener('input', update);
  embedCheck?.addEventListener('change', update);
  sampleBtn?.addEventListener('click', () => {
    input.value = SAMPLE_ID;
    update();
    input.focus();
  });

  copyBtn.addEventListener('click', async () => {
    if (copyBtn.disabled) return;
    const text = urlBox.textContent.trim();
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const sel = window.getSelection();
      const range = document.createRange();
      range.selectNodeContents(urlBox);
      sel.removeAllRanges();
      sel.addRange(range);
    }
    copyBtn.textContent = 'Copied URL';
    if (copyTimeout) clearTimeout(copyTimeout);
    copyTimeout = setTimeout(() => {
      copyBtn.textContent = 'Copy invite URL';
    }, 1800);
  });

  update();
}

initSimulator();
initInviteBuilder();
