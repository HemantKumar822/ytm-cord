// ytm-cord v0.2.1 interactive deck, tray simulator, motions, and OAuth2 invite builder

const HERO_TRACKS = [
  {
    cmd: 'daft punk around the world',
    kicker: 'Now Playing · VISIONOS itag 251',
    title: 'Around the World',
    artist: 'Daft Punk',
    duration: '7:09',
    album: 'Homework',
    foot: '4 parallel range workers · DAVE E2EE active',
  },
  {
    cmd: 'https://music.youtube.com/watch?v=4xDzrJKXOOY',
    kicker: 'Now Playing · HLS fallback itag 234',
    title: 'Synthwave Radio (24/7 Mix)',
    artist: 'Lofi Girl Synthwave',
    duration: 'Live',
    album: 'YouTube Music Stream',
    foot: 'Lazy YtmCompose · AudioStream active',
  },
  {
    cmd: 'nujabes feather',
    kicker: 'Now Playing · VISIONOS itag 251',
    title: 'Feather (feat. Cise Starr)',
    artist: 'Nujabes',
    duration: '2:55',
    album: 'Modal Soul',
    foot: 'SponsorBlock checked · 0 skip segments',
  },
];

const TAPE_FRAMES = [
  '+----------------+\n| YTM-CORD  TAPE |\n|  (o)======(o)  |\n|  [■]  PLAYING  |\n+----------------+',
  '+----------------+\n| YTM-CORD  TAPE |\n|  (\\)======(\\)  |\n|  [■]  PLAYING  |\n+----------------+',
  '+----------------+\n| YTM-CORD  TAPE |\n|  (|)======(|)  |\n|  [■]  PLAYING  |\n+----------------+',
  '+----------------+\n| YTM-CORD  TAPE |\n|  (/)======(/)  |\n|  [■]  PLAYING  |\n+----------------+',
];

const COMMAND_DATA = {
  play: {
    invocation: '/play query: daft punk around the world',
    statusTag: 'Track active in General VC',
    telemetry: 'VISIONOS itag 251 (Opus) · 48 kHz',
    author: 'Now Playing',
    title: 'Around the World',
    fields: [
      { k: 'Artist', v: 'Daft Punk' },
      { k: 'Duration', v: '7:09' },
      { k: 'Album', v: 'Homework' },
    ],
    footer: 'Requested by @alex · Lazy YtmCompose stream active',
  },
  search: {
    invocation: '/search query: midnight city',
    statusTag: 'Awaiting selection (60s)',
    telemetry: 'WEB_REMIX search_songs · top 5',
    author: 'ytm-cord Search',
    title: 'Search results for "midnight city"',
    results: [
      { title: 'Midnight City', artist: 'M83', duration: '4:03', album: "Hurry Up, We're Dreaming" },
      { title: 'Midnight City (Remix)', artist: 'M83', duration: '6:01', album: 'Midnight City' },
      { title: 'Wait', artist: 'M83', duration: '5:43', album: "Hurry Up, We're Dreaming" },
      { title: 'Reunion', artist: 'M83', duration: '3:55', album: "Hurry Up, We're Dreaming" },
      { title: 'Steve McQueen', artist: 'M83', duration: '3:48', album: "Hurry Up, We're Dreaming" },
    ],
    footer: 'Pick a track below to simulate queuing it.',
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
    telemetry: 'RawAdapter f32 PCM · 4 range workers',
    author: 'Now Playing',
    title: 'Midnight City',
    progress: '[██████░░░░░░░░░░]  1:42 / 4:03',
    fields: [
      { k: 'Artist', v: 'M83' },
      { k: 'Requested by', v: '@maya' },
      { k: 'Album', v: "Hurry Up, We're Dreaming" },
    ],
    footer: 'Loop: Off · Radio: On · Elapsed: 1:42',
  },
  skip: {
    invocation: '/skip count: 1',
    statusTag: 'Advanced via TrackEvent::End',
    telemetry: 'UUID guard matched · next track popped',
    author: 'Skipped Track',
    title: 'Started: Genesis',
    fields: [
      { k: 'Artist', v: 'Justice' },
      { k: 'Duration', v: '3:54' },
      { k: 'Album', v: 'Cross' },
    ],
    footer: 'Remaining in queue: 1 track · Requested by @alex',
  },
  radio: {
    invocation: '/radio enabled: true',
    statusTag: 'Autoplay radio active',
    telemetry: 'ytm::radio seed · continuous queue',
    author: 'Autoplay Radio',
    title: 'Autoplay radio is now enabled',
    desc: 'When GuildState::queue empties after the active track finishes, ytm-engine fetches related YouTube Music tracks via ytm::radio.',
    radioTrack: 'Nightcall — Kavinsky (4:18)',
    footer: 'Idle disconnect timer (300s) waits while radio is active.',
  },
};

const reducedMotion = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches;

function initScrollReveals() {
  const els = [...document.querySelectorAll('[data-reveal]')];
  if (!els.length) return;
  if (reducedMotion() || !('IntersectionObserver' in window)) {
    els.forEach((el) => el.classList.add('is-visible'));
    return;
  }
  const obs = new IntersectionObserver(
    (entries) => {
      entries.forEach((entry) => {
        if (entry.isIntersecting) {
          entry.target.classList.add('is-visible');
          obs.unobserve(entry.target);
        }
      });
    },
    { threshold: 0.08 }
  );
  els.forEach((el) => obs.observe(el));
}

function initMobileNav() {
  const toggle = document.getElementById('nav-toggle');
  const drawer = document.getElementById('mobile-drawer');
  if (!toggle || !drawer) return;

  toggle.addEventListener('click', () => {
    const open = drawer.classList.toggle('is-open');
    toggle.setAttribute('aria-expanded', String(open));
  });

  drawer.querySelectorAll('a').forEach((link) => {
    link.addEventListener('click', () => {
      drawer.classList.remove('is-open');
      toggle.setAttribute('aria-expanded', 'false');
    });
  });
}

function initHeroDeck() {
  const toggleBtn = document.getElementById('hero-toggle-btn');
  const nextBtn = document.getElementById('hero-next-btn');
  const eq = document.getElementById('hero-eq');
  const tape = document.getElementById('hero-tape');
  const vcLabel = document.getElementById('hero-vc-label');
  const slash = document.getElementById('hero-slash');
  const kicker = document.getElementById('hero-embed-kicker');
  const title = document.getElementById('hero-embed-title');
  const artist = document.getElementById('hero-artist');
  const duration = document.getElementById('hero-duration');
  const album = document.getElementById('hero-album');
  const foot = document.getElementById('hero-foot');
  if (!toggleBtn || !nextBtn || !tape) return;

  let playing = true;
  let trackIdx = 0;
  let frame = 0;

  function renderDeck() {
    const t = HERO_TRACKS[trackIdx];
    slash.innerHTML = '';
    const b = document.createElement('b');
    b.textContent = '/play';
    slash.append(b, ` ${t.cmd}`);
    kicker.textContent = t.kicker;
    title.textContent = t.title;
    artist.textContent = t.artist;
    duration.textContent = t.duration;
    album.textContent = t.album;
    foot.textContent = t.foot;

    eq.classList.toggle('is-paused', !playing);
    toggleBtn.textContent = playing ? 'Pause' : 'Resume';
    vcLabel.textContent = playing ? 'Connected: General VC' : 'Paused: General VC';
    if (!playing) {
      tape.textContent = '+----------------+\n| YTM-CORD  TAPE |\n|  (o)------(o)  |\n|  [||] PAUSED   |\n+----------------+';
    } else {
      tape.textContent = TAPE_FRAMES[frame % TAPE_FRAMES.length];
    }
  }

  setInterval(() => {
    if (!playing || reducedMotion()) return;
    frame = (frame + 1) % TAPE_FRAMES.length;
    tape.textContent = TAPE_FRAMES[frame];
  }, 420);

  toggleBtn.addEventListener('click', () => {
    playing = !playing;
    renderDeck();
  });

  nextBtn.addEventListener('click', () => {
    trackIdx = (trackIdx + 1) % HERO_TRACKS.length;
    playing = true;
    renderDeck();
  });
}

function initSimulator() {
  const buttons = [...document.querySelectorAll('.cmd-key')];
  const output = document.getElementById('sim-discord-output');
  const statusTag = document.getElementById('sim-status-tag');
  const telemetry = document.getElementById('sim-telemetry');
  const stages = [...document.querySelectorAll('#pipeline-steps .pipe-item')];
  if (!buttons.length || !output) return;

  let radioEnabled = true;
  let stageTimer = null;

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
    stageTimer = setInterval(step, 140);
  }

  function renderFields(entries) {
    const grid = document.createElement('div');
    grid.className = 'disc-embed__grid';
    entries.forEach((f) => {
      const box = document.createElement('div');
      const k = document.createElement('span');
      k.textContent = f.k;
      const v = document.createElement('b');
      v.textContent = f.v;
      box.append(k, v);
      grid.append(box);
    });
    return grid;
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

    const wrap = document.createElement('div');

    const botRow = document.createElement('div');
    botRow.className = 'disc-bot-row';
    const avatar = document.createElement('img');
    avatar.className = 'disc-bot-avatar';
    avatar.src = 'logo.png';
    avatar.alt = 'ytm-cord';
    avatar.width = 26;
    avatar.height = 26;
    const botName = document.createElement('span');
    botName.className = 'disc-bot-name';
    botName.textContent = 'ytm-cord';
    const appTag = document.createElement('span');
    appTag.className = 'disc-app-tag';
    appTag.textContent = 'APP';
    botRow.append(avatar, botName, appTag);

    const embed = document.createElement('div');
    embed.className = 'disc-embed';

    if (cmdKey === 'search' && pickedTrack) {
      const kicker = document.createElement('div');
      kicker.className = 'disc-embed__kicker';
      kicker.textContent = 'Now Playing';
      const title = document.createElement('div');
      title.className = 'disc-embed__title';
      title.textContent = pickedTrack.title;
      const fields = renderFields([
        { k: 'Artist', v: pickedTrack.artist },
        { k: 'Duration', v: pickedTrack.duration },
        { k: 'Album', v: pickedTrack.album },
      ]);
      const foot = document.createElement('div');
      foot.className = 'disc-embed__foot';
      foot.textContent = 'Selected from /search menu · Stream active in General VC';
      embed.append(kicker, title, fields, foot);
      statusTag.textContent = `Playing ${pickedTrack.title} in General VC`;
    } else if (cmdKey === 'search') {
      const kicker = document.createElement('div');
      kicker.className = 'disc-embed__kicker';
      kicker.textContent = data.author;
      const title = document.createElement('div');
      title.className = 'disc-embed__title';
      title.textContent = data.title;
      const list = document.createElement('div');
      list.className = 'disc-pick-list';
      data.results.forEach((item, idx) => {
        const pick = document.createElement('button');
        pick.type = 'button';
        pick.className = 'disc-pick-btn';
        const left = document.createElement('span');
        left.textContent = `${idx + 1}. ${item.title} — ${item.artist}`;
        const right = document.createElement('span');
        right.className = 'mono';
        right.textContent = item.duration;
        pick.append(left, right);
        pick.addEventListener('click', () => {
          animatePipeline();
          renderCommand('search', item);
        });
        list.append(pick);
      });
      const foot = document.createElement('div');
      foot.className = 'disc-embed__foot';
      foot.textContent = data.footer;
      embed.append(kicker, title, list, foot);
    } else if (cmdKey === 'queue') {
      const kicker = document.createElement('div');
      kicker.className = 'disc-embed__kicker';
      kicker.textContent = data.author;
      const title = document.createElement('div');
      title.className = 'disc-embed__title';
      title.textContent = data.title;
      const now = document.createElement('div');
      now.className = 'mono';
      now.style.fontSize = '12.5px';
      now.textContent = `Now Playing: ${data.nowPlaying}`;
      const list = document.createElement('div');
      list.style.display = 'grid';
      list.style.gap = '4px';
      list.style.fontSize = '13px';
      list.style.color = 'var(--ink-2)';
      data.upNext.forEach((line) => {
        const row = document.createElement('div');
        row.textContent = line;
        list.append(row);
      });
      const foot = document.createElement('div');
      foot.className = 'disc-embed__foot';
      foot.textContent = data.footer;
      embed.append(kicker, title, now, list, foot);
    } else if (cmdKey === 'radio') {
      const kicker = document.createElement('div');
      kicker.className = 'disc-embed__kicker';
      kicker.textContent = data.author;
      const title = document.createElement('div');
      title.className = 'disc-embed__title';
      title.textContent = radioEnabled ? 'Autoplay radio is now enabled' : 'Autoplay radio is now disabled';
      const desc = document.createElement('div');
      desc.style.fontSize = '13px';
      desc.style.color = 'var(--ink-2)';
      desc.textContent = data.desc;
      const bar = document.createElement('div');
      bar.className = 'disc-radio-bar';
      const nextText = document.createElement('span');
      nextText.className = 'mono';
      nextText.style.fontSize = '12px';
      nextText.textContent = radioEnabled ? `Next seed: ${data.radioTrack}` : 'Queue stops after current track';
      const toggle = document.createElement('button');
      toggle.type = 'button';
      toggle.className = 'btn btn--secondary btn--sm';
      toggle.textContent = radioEnabled ? 'Disable radio' : 'Enable radio';
      toggle.addEventListener('click', () => {
        radioEnabled = !radioEnabled;
        animatePipeline();
        renderCommand('radio');
      });
      bar.append(nextText, toggle);
      const foot = document.createElement('div');
      foot.className = 'disc-embed__foot';
      foot.textContent = data.footer;
      embed.append(kicker, title, desc, bar, foot);
    } else {
      const kicker = document.createElement('div');
      kicker.className = 'disc-embed__kicker';
      kicker.textContent = data.author;
      const title = document.createElement('div');
      title.className = 'disc-embed__title';
      title.textContent = data.title;
      embed.append(kicker, title);
      if (data.progress) {
        const prog = document.createElement('div');
        prog.className = 'disc-progress';
        prog.textContent = data.progress;
        embed.append(prog);
      }
      const fields = renderFields(data.fields);
      const foot = document.createElement('div');
      foot.className = 'disc-embed__foot';
      foot.textContent = data.footer;
      embed.append(fields, foot);
    }

    wrap.append(botRow, embed);
    output.append(invoke, wrap);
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

function initTrayWalkthrough() {
  const stepCards = [...document.querySelectorAll('#walkthrough-steps .step-card')];
  const trayItems = [...document.querySelectorAll('.tray-menu-item[data-tray-action]')];
  const trayNote = document.getElementById('tray-preview-note');
  const autostartItem = document.getElementById('tray-autostart-item');
  const statusLine = document.getElementById('tray-status-line');
  let autostartOn = true;

  stepCards.forEach((card) => {
    card.addEventListener('click', () => {
      stepCards.forEach((c) => c.classList.toggle('is-selected', c === card));
    });
  });

  trayItems.forEach((item) => {
    item.addEventListener('click', () => {
      const act = item.dataset.trayAction;
      trayItems.forEach((x) => x.classList.toggle('is-active', x === item));
      if (act === 'autostart') {
        autostartOn = !autostartOn;
        autostartItem.textContent = autostartOn ? '✓ Start with Windows' : '  Start with Windows';
        trayNote.textContent = autostartOn ? 'Login auto-start enabled' : 'Login auto-start disabled';
      } else if (act === 'restart') {
        statusLine.textContent = '◌ Restarting bot...';
        trayNote.textContent = 'Reloading .env config';
        setTimeout(() => {
          statusLine.textContent = '● Online: ytm-cord (2 servers)';
          trayNote.textContent = 'Online · 2 servers';
        }, 700);
      } else if (act === 'setup') {
        trayNote.textContent = 'Native Control Window open';
      } else if (act === 'invite') {
        trayNote.textContent = 'Invite URL opened in browser';
      } else if (act === 'logs') {
        trayNote.textContent = 'Opened ytm-cord.log';
      } else if (act === 'quit') {
        trayNote.textContent = 'Voice calls closed cleanly';
      }
    });
  });
}

function initReferenceTabs() {
  const tabs = [...document.querySelectorAll('.cmd-tab')];
  const panels = [...document.querySelectorAll('.cmd-panel')];
  if (!tabs.length || !panels.length) return;

  tabs.forEach((tab) => {
    tab.addEventListener('click', () => {
      const key = tab.dataset.tab;
      tabs.forEach((t) => t.setAttribute('aria-selected', String(t === tab)));
      panels.forEach((p) => {
        p.hidden = p.dataset.panel !== key;
      });
    });
  });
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

initScrollReveals();
initMobileNav();
initHeroDeck();
initSimulator();
initTrayWalkthrough();
initReferenceTabs();
initInviteBuilder();
