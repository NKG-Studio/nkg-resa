import * as THREE from 'three';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import { OBJLoader } from 'three/addons/loaders/OBJLoader.js';
import { RoomEnvironment } from 'three/addons/environments/RoomEnvironment.js';
import {
  createElement, Box, Download, File, FileText, GripHorizontal, Hand, Image, Maximize,
  Minus, MousePointer2, Orbit, PanelLeft, Plus, Search, SlidersHorizontal, StickyNote,
  Trash2, Upload,
} from 'lucide';

const $ = id => document.getElementById(id);
const canvas = $('canvas');
const world = $('world');
const library = $('library');
const inspector = $('inspector');
const search = $('search');
const kinds = { image: '图片', model: '模型', note: '便签', file: '文件' };
const icons = {
  image: Image, model: Box, note: StickyNote, file: File, download: Download,
  trash: Trash2, details: SlidersHorizontal, select: MousePointer2, hand: Hand,
  plus: Plus, minus: Minus, fit: Maximize, panel: PanelLeft, search: Search, upload: Upload,
};
const icon = glyph => createElement(glyph, { 'aria-hidden': 'true' });
for (const node of document.querySelectorAll('[data-icon]')) node.prepend(icon(icons[node.dataset.icon]));
for (const button of document.querySelectorAll('[title]')) button.setAttribute('aria-label', button.title);

function element(tag, className, text) {
  const node = document.createElement(tag);
  node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

const entries = new Map();
let selected = null;
let toastTimer;
function toast(message, delay = 3800) {
  clearTimeout(toastTimer);
  $('toast').textContent = message;
  $('toast').hidden = false;
  if (delay) toastTimer = setTimeout(() => { $('toast').hidden = true; }, delay);
}

const fileUrl = item => `api/files/${item.id}`;
const json = (method, data) => ({ method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(data) });
async function request(url, options) {
  const response = await fetch(url, options);
  if (!response.ok) throw new Error(await response.text() || `请求失败 (${response.status})`);
  return response;
}

// Serialize PUTs per item. Changes made while a write is in flight follow it,
// never allowing an older response to overwrite a newer edit.
const unsaved = new Set();
const failures = new Map();
function updateWarning() {
  $('saveError').hidden = !failures.size;
  if (failures.size) $('saveError').textContent = `保存失败，点此重试 · ${failures.values().next().value}`;
}
function change(entry, delay = 350) {
  entry.dirty = true;
  unsaved.add(entry);
  clearTimeout(entry.timer);
  if (delay) entry.timer = setTimeout(() => save(entry), delay);
  else save(entry);
}
async function save(entry) {
  clearTimeout(entry.timer);
  if (entry.writing || !entry.dirty || entry.removing) return;
  entry.writing = true;
  entry.dirty = false;
  const options = json('PUT', entry.item);
  options.keepalive = document.hidden && options.body.length < 16000;
  try {
    await request(`api/items/${entry.item.id}`, options);
    failures.delete(entry);
    if (!entry.dirty) unsaved.delete(entry);
  } catch (error) {
    if (!entry.removing) failures.set(entry, error.message);
  } finally {
    entry.writing = false;
    updateWarning();
    if (entry.dirty) save(entry);
    else if (search.value && !entry.removing) refreshSearch();
  }
}
$('saveError').onclick = () => { for (const entry of failures.keys()) change(entry, 0); };
document.addEventListener('visibilitychange', () => {
  if (document.hidden) for (const entry of unsaved) save(entry);
});
let importing = 0;
window.addEventListener('beforeunload', event => {
  if (!unsaved.size && !importing) return;
  for (const entry of unsaved) save(entry);
  event.preventDefault();
  event.returnValue = true;
});

// One shared WebGL context. Each visible card retains the last rendered frame
// in a regular canvas, so static models require no animation loop or redraw on pan.
let renderer;
let lighting;
let loadedModels = 0;
function getRenderer() {
  if (renderer) return renderer;
  const webgl = new THREE.WebGLRenderer({ alpha: true, antialias: true });
  webgl.toneMapping = THREE.ACESFilmicToneMapping;
  const pmrem = new THREE.PMREMGenerator(webgl);
  const room = new RoomEnvironment();
  lighting = pmrem.fromScene(room, 0.04);
  room.dispose();
  pmrem.dispose();
  renderer = webgl;
  return renderer;
}
function disposeScenes(scenes) {
  const resources = new Set();
  for (const scene of scenes) scene.traverse(node => {
    if (node.geometry) resources.add(node.geometry);
    if (node.skeleton) resources.add(node.skeleton);
    if (!node.material) return;
    for (const material of Array.isArray(node.material) ? node.material : [node.material]) {
      if (resources.has(material)) continue;
      resources.add(material);
      for (const value of Object.values(material)) if (value?.isTexture) resources.add(value);
    }
  });
  for (const resource of resources) {
    if (resource.isTexture) resource.image?.close?.();
    resource.dispose();
  }
}
async function readModel(item, signal) {
  const response = await request(fileUrl(item), { signal });
  if (/\.obj$/i.test(item.name)) {
    const scene = new OBJLoader().parse(await response.text());
    return { scene, scenes: [scene] };
  }
  const manager = new THREE.LoadingManager();
  manager.setURLModifier(url => {
    if (url.startsWith('blob:') || url.startsWith('data:')) return url;
    throw new Error('GLB 包含外部资源');
  });
  return new GLTFLoader(manager).parseAsync(await response.arrayBuffer(), '');
}
const defaultYaw = 0.55, defaultPitch = 0.31;
function releaseModel(entry) {
  const model = entry.model;
  clearTimeout(model.expiry);
  model.loader?.abort();
  model.loader = null;
  if (model.scenes) {
    disposeScenes(model.scenes);
    model.scenes = model.scene = model.camera = null;
    renderer?.renderLists.dispose();
    if (--loadedModels === 0 && renderer) {
      lighting.dispose();
      renderer.dispose();
      renderer.forceContextLoss();
      lighting = renderer = null;
    }
  }
  if (model.frame) cancelAnimationFrame(model.frame);
  model.frame = 0;
  model.surface.width = model.surface.height = 0;
  model.status.hidden = false;
}
function drawModel(entry, force = false) {
  const m = entry.model;
  if (!m.scene || !m.visible) return;
  const width = Math.max(96, Math.min(1536, Math.ceil(entry.item.width * view.zoom * devicePixelRatio)));
  if (!force && m.surface.width === width) return;
  const height = Math.round(width * 0.75);
  const renderer = getRenderer();
  if (renderer.domElement.width !== width || renderer.domElement.height !== height) renderer.setSize(width, height, false);
  const distance = 3.6 * m.radius;
  m.camera.position.setFromSphericalCoords(distance, Math.PI / 2 - m.pitch, m.yaw).add(m.center);
  m.camera.lookAt(m.center);
  renderer.render(m.scene, m.camera);
  if (m.surface.width !== width) {
    m.surface.width = width;
    m.surface.height = height;
  }
  const context = m.surface.getContext('2d');
  context.globalCompositeOperation = 'copy';
  context.drawImage(renderer.domElement, 0, 0);
}
async function showModel(entry) {
  const m = entry.model;
  clearTimeout(m.expiry);
  if (m.loader || m.failed) return;
  if (m.scene) return drawModel(entry);
  m.loader = new AbortController();
  const { signal } = m.loader;
  try {
    const { scene, scenes } = await readModel(entry.item, signal);
    if (signal.aborted) return disposeScenes(scenes);
    m.scenes = scenes;
    loadedModels++;
    const bounds = new THREE.Box3().setFromObject(scene);
    const { center, radius } = bounds.getBoundingSphere(new THREE.Sphere());
    if (!(radius > 0 && Number.isFinite(radius))) throw new Error('模型没有可显示的几何体');
    getRenderer();
    m.center = center;
    m.radius = radius;
    m.camera = new THREE.PerspectiveCamera(36, 4 / 3, radius / 100, radius * 10);
    m.scene = new THREE.Scene();
    m.scene.environment = lighting.texture;
    m.scene.add(scene, new THREE.HemisphereLight(0xffffff, 0xaaaac8, 1.6));
    const sun = new THREE.DirectionalLight(0xfff3df, 2.2);
    sun.position.set(3, 6, 4);
    m.scene.add(sun);
    drawModel(entry);
    m.status.hidden = true;
  } catch (error) {
    if (signal.aborted) return;
    releaseModel(entry);
    m.failed = true;
    m.status.className = 'failure';
    m.status.textContent = error.message === 'GLB 包含外部资源' ? error.message : '无法预览模型';
    console.warn(error);
  } finally {
    if (!signal.aborted) m.loader = null;
  }
}
const visibleModels = new Set();
const visibility = new IntersectionObserver(changes => {
  for (const { target, isIntersecting } of changes) {
    const entry = entries.get(Number(target.dataset.id));
    if (!entry) continue;
    const m = entry.model;
    m.visible = isIntersecting;
    if (isIntersecting) {
      visibleModels.add(entry);
      showModel(entry);
    } else {
      visibleModels.delete(entry);
      m.expiry = setTimeout(() => releaseModel(entry), 15000);
    }
  }
});
function modelPreview(entry) {
  const preview = element('div', 'preview');
  const surface = document.createElement('canvas');
  surface.width = surface.height = 0;
  surface.title = '拖动旋转 · 双击复位';
  const status = element('span', 'muted', '加载中…');
  preview.append(status, surface, icon(Orbit));
  entry.model = { surface, status, yaw: defaultYaw, pitch: defaultPitch };
  visibility.observe(entry.card);
  return preview;
}

// The world uses CSS pixels at 100%. All input, including zoom anchors and
// file drops, passes through the same screen-to-world conversion.
const view = history.state?.view ?? { x: 0, y: 0, zoom: 1 };
const narrow = matchMedia('(max-width: 760px)');
const clamp = (n, lo, hi) => Math.min(hi, Math.max(lo, n));
const point = (x, y) => ({ x: (x - view.x) / view.zoom, y: (y - view.y) / view.zoom });
function workspace() {
  const left = library.classList.contains('folded') ? 0 : library.getBoundingClientRect().right;
  const right = inspector.hidden || inspector.classList.contains('compact') ? innerWidth : inspector.getBoundingClientRect().left;
  const width = right - left;
  return {
    x: width > 220 ? left + width / 2 : innerWidth / 2, y: (innerHeight - 60) / 2,
    width: Math.max(120, width - 80), height: Math.max(100, innerHeight - 150),
  };
}
let viewTimer, lastZoom;
function paintView() {
  const { x, y, zoom } = view;
  world.style.transform = `translate(${x}px, ${y}px) scale(${zoom})`;
  const step = 24 * zoom * 2 ** -Math.floor(Math.log2(zoom));
  if (zoom !== lastZoom) {
    lastZoom = zoom;
    world.style.setProperty('--inverse', 1 / zoom);
    world.style.setProperty('--stroke', `${2 / zoom}px`);
    canvas.style.backgroundSize = `${step}px ${step}px`;
    $('scale').textContent = `${Number((zoom * 100).toFixed(zoom < .1 ? 1 : 0))}%`;
  }
  canvas.style.backgroundPosition = `${x % step - step / 2}px ${y % step - step / 2}px`;
  clearTimeout(viewTimer);
  viewTimer = setTimeout(() => {
    history.replaceState({ view }, '');
    for (const entry of visibleModels) drawModel(entry);
  }, 150);
}
function centerAt(anchor, zoom, target = workspace()) {
  view.zoom = clamp(zoom, .001, 8);
  view.x = target.x - anchor.x * view.zoom;
  view.y = target.y - anchor.y * view.zoom;
  paintView();
}
function zoomAt(zoom, target = workspace()) {
  centerAt(point(target.x, target.y), zoom, target);
}
function cardHeight(entry) {
  const height = entry.card.offsetHeight;
  return entry.item.kind === 'image' && height <= 34 ? 34 + entry.item.width * 1.2 : height;
}
function fitAll() {
  const area = workspace();
  if (!entries.size) return centerAt({ x: 0, y: 0 }, 1, area);
  let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
  for (const entry of entries.values()) {
    const { x, y, width } = entry.item;
    minX = Math.min(minX, x);
    minY = Math.min(minY, y);
    maxX = Math.max(maxX, x + width);
    maxY = Math.max(maxY, y + cardHeight(entry));
  }
  centerAt({ x: (minX + maxX) / 2, y: (minY + maxY) / 2 },
    Math.min(1, area.width / (maxX - minX), area.height / (maxY - minY)), area);
}
$('fit').onclick = fitAll;
$('scale').onclick = () => zoomAt(1);
$('in').onclick = () => zoomAt(view.zoom * 1.25);
$('out').onclick = () => zoomAt(view.zoom / 1.25);
canvas.addEventListener('wheel', event => {
  const target = event.target;
  if (target.matches('textarea') && target.scrollHeight > target.clientHeight && !event.ctrlKey) return;
  event.preventDefault();
  if (gesture) return;
  const delta = event.deltaY * (event.deltaMode ? 18 : 1);
  zoomAt(view.zoom * Math.exp(-delta * (event.ctrlKey ? .009 : .0016)), { x: event.clientX, y: event.clientY });
}, { passive: false });

// Asset list and inspector. Keep card and row identity stable through edits,
// including while an IME composition or a pointer capture is active.
let activeKind = '';
let matches = null;
let searchTimer;
let searchController;
function filterList() {
  let count = 0;
  for (const { item, row } of entries.values()) {
    row.hidden = Boolean(activeKind && activeKind !== item.kind || matches && !matches.has(item.id));
    if (!row.hidden) count++;
  }
  $('count').textContent = count;
  $('noResults').hidden = count !== 0 || entries.size === 0;
}
function refreshSearch() {
  clearTimeout(searchTimer);
  searchController?.abort();
  const query = search.value.trim();
  if (!query) {
    matches = null;
    return filterList();
  }
  searchTimer = setTimeout(async () => {
    searchController = new AbortController();
    const { signal } = searchController;
    try {
      const result = await request(`api/items?q=${encodeURIComponent(query)}`, { signal });
      const items = await result.json();
      if (signal.aborted) return;
      matches = new Set(items.map(item => item.id));
      filterList();
    } catch (error) {
      if (!signal.aborted) toast(error.message);
    }
  }, 140);
}
search.oninput = refreshSearch;
$('types').onclick = event => {
  const button = event.target.closest('button');
  if (!button) return;
  activeKind = button.dataset.kind;
  for (const child of $('types').children) child.setAttribute('aria-pressed', child === button);
  filterList();
};
function fold(state) {
  library.classList.toggle('folded', state);
  $('fold').setAttribute('aria-expanded', !state);
  if (!state && narrow.matches) select(null);
}
function compact(state) {
  inspector.classList.toggle('compact', state);
  $('details').setAttribute('aria-expanded', !state);
}
$('fold').onclick = () => fold(!library.classList.contains('folded'));
$('details').onclick = () => compact(!inspector.classList.contains('compact'));
narrow.onchange = () => { fold(narrow.matches); compact(narrow.matches); };
narrow.onchange();
function select(entry) {
  if (entry === selected) return;
  if (selected) {
    selected.card.classList.remove('selected');
    selected.row.removeAttribute('aria-current');
    save(selected);
  }
  selected = entry;
  inspector.hidden = !entry;
  if (!entry) return;
  if (narrow.matches) fold(true);
  entry.card.classList.add('selected');
  entry.row.setAttribute('aria-current', true);
  const { item, suffix } = entry;
  const note = item.kind === 'note';
  $('kind').textContent = kinds[item.kind];
  $('download').hidden = note;
  $('download').href = fileUrl(item);
  $('download').download = item.name;
  $('name').value = item.name.slice(0, item.name.length - suffix.length);
  $('extension').textContent = suffix;
  $('extension').hidden = !suffix;
  $('description').textContent = note ? '正文' : '备注';
  $('text').placeholder = note ? '写下想法…' : '添加备注或关键词';
  $('text').value = item.text;
}
function locate(entry) {
  select(entry);
  const { x, y, width } = entry.item;
  const area = workspace();
  const height = cardHeight(entry);
  centerAt({ x: x + width / 2, y: y + height / 2 }, Math.min(1, area.width / width, area.height / height), area);
}
function updateLabel(entry) {
  const { name, kind, text } = entry.item;
  entry.label.textContent = entry.title.textContent = entry.row.title = name;
  entry.caption.textContent = text.trim().slice(0, 100) || kinds[kind];
  if (entry.body) entry.body.setAttribute('aria-label', name);
}
$('name').oninput = () => {
  const entry = selected;
  const name = $('name').value.trim() + entry.suffix;
  if (name === entry.suffix || Array.from(name).length > 255 || /[\p{Cc}/\\]/u.test(name)) return;
  if (name === entry.item.name) return;
  entry.item.name = $('download').download = name;
  updateLabel(entry);
  change(entry);
};
$('name').onblur = () => {
  if (!selected) return;
  const { item, suffix } = selected;
  const value = item.name.slice(0, item.name.length - suffix.length);
  if (value !== $('name').value.trim()) toast('名称不能为空、超过 255 字或包含路径符号');
  $('name').value = value;
  save(selected);
};
$('name').onkeydown = event => { if (event.key === 'Enter' && !event.isComposing) $('name').blur(); };
function editText(entry, input) {
  let value = input.value;
  if (value.includes('\0')) value = input.value = value.replaceAll('\0', '');
  if (value.length > 100000) {
    let count = 0, end = 0;
    for (const char of value) {
      if (++count > 100000) {
        value = input.value = value.slice(0, end);
        toast('正文最多 100000 字');
        break;
      }
      end += char.length;
    }
  }
  entry.item.text = value;
  if (input !== $('text') && selected === entry) $('text').value = value;
  if (entry.body && input !== entry.body) entry.body.value = value;
  updateLabel(entry);
  change(entry);
}
$('text').oninput = () => editText(selected, $('text'));
$('text').onblur = () => { if (selected) save(selected); };
function position(entry) {
  const { x, y, width } = entry.item;
  entry.card.style.transform = `translate(${x}px, ${y}px)`;
  entry.card.style.width = `${width}px`;
}
function picture(item, className) {
  const image = element('img', className);
  image.alt = '';
  image.draggable = false;
  image.decoding = 'async';
  image.loading = 'lazy';
  if (className === 'picture') {
    image.style.aspectRatio = 'auto 4 / 3';
    image.onload = () => { image.style.aspectRatio = ''; };
  }
  image.onerror = () => image.replaceWith(className === 'thumb' ? icon(Image) : element('div', 'failure', '无法预览图片'));
  image.src = fileUrl(item);
  return image;
}
function addItem(item) {
  if (entries.has(item.id)) return entries.get(item.id);
  const { id, name, kind } = item;
  const suffix = kind !== 'note' && name.lastIndexOf('.') > 0 ? name.slice(name.lastIndexOf('.')) : '';
  const card = element('article', `card ${kind}`);
  const row = element('button', 'asset');
  const title = element('span', 'clip grow');
  const label = element('span', 'clip');
  const caption = element('span', 'muted clip');
  const entry = { item, suffix, card, row, title, label, caption };
  entries.set(id, entry);
  const head = element('div', 'row card-head');
  head.append(icon(icons[kind]), title, icon(GripHorizontal));
  card.append(head);
  card.dataset.id = id;
  position(entry);
  if (kind === 'image') card.append(picture(item, 'picture'));
  if (kind === 'model') card.append(modelPreview(entry));
  if (kind === 'note') {
    const body = entry.body = document.createElement('textarea');
    body.placeholder = '写下想法…';
    body.value = item.text;
    body.onfocus = () => select(entry);
    body.oninput = () => editText(entry, body);
    body.onblur = () => save(entry);
    card.append(body);
  }
  if (kind === 'file') {
    const doc = element('div', 'document', suffix.slice(1, 10).toUpperCase() || kinds.file);
    doc.prepend(icon(FileText));
    card.append(doc);
  }
  const handle = element('div', 'resize');
  handle.title = '调整大小';
  card.append(handle);
  world.append(card);
  const thumb = kind === 'image' ? picture(item, 'thumb') : element('div', `thumb ${kind}`);
  if (kind !== 'image') thumb.append(icon(icons[kind]));
  const info = element('span', 'grow');
  info.append(label, caption);
  row.append(thumb, info);
  row.onclick = () => locate(entry);
  $('assets').prepend(row);
  updateLabel(entry);
  $('empty').hidden = true;
  return entry;
}
function confirmRemoval() {
  if (!selected || selected.removing) return;
  $('removeName').textContent = selected.item.name;
  $('confirmation').returnValue = 'cancel';
  $('confirmation').showModal();
}
$('delete').onclick = confirmRemoval;
$('confirmation').onclose = async () => {
  if ($('confirmation').returnValue !== 'delete') return;
  const entry = selected;
  entry.removing = true;
  clearTimeout(entry.timer);
  try {
    await request(`api/items/${entry.item.id}`, { method: 'DELETE' });
    if (entry === selected) select(null);
    if (entry.model) {
      visibility.unobserve(entry.card);
      visibleModels.delete(entry);
      releaseModel(entry);
    }
    entries.delete(entry.item.id);
    failures.delete(entry);
    unsaved.delete(entry);
    entry.card.remove();
    entry.row.remove();
    updateWarning();
    filterList();
    $('empty').hidden = Boolean(entries.size);
  } catch (error) {
    entry.removing = false;
    if (unsaved.has(entry)) change(entry, 0);
    toast(error.message);
  }
};

// Import sequentially to stream large files directly from the browser's File
// objects and avoid buffering an entire multi-file drop in JavaScript.
async function importFiles(files, anchor) {
  if (!files.length) return;
  importing++;
  let failure = '', failed = 0, last;
  const columns = Math.ceil(Math.sqrt(files.length));
  for (let i = 0; i < files.length; i++) {
    const file = files[i];
    toast(`正在导入 ${i + 1} / ${files.length} · ${file.name}`, 0);
    const params = new URLSearchParams({ name: file.name,
      x: anchor.x - 150 + (i % columns - (columns - 1) / 2) * 400,
      y: anchor.y - 110 + (Math.floor(i / columns) - (Math.ceil(files.length / columns) - 1) / 2) * 460,
    });
    try {
      if (!file.size || file.size > 1024 ** 3) throw new Error('文件为空或超过 1 GiB');
      const response = await request(`api/items?${params}`, {
        method: 'POST', headers: { 'Content-Type': 'application/octet-stream' }, body: file,
      });
      last = addItem(await response.json());
    } catch (error) {
      failure ||= `${file.name}：${error.message}`;
      failed++;
    }
  }
  importing--;
  refreshSearch();
  if (last) select(last);
  if (failed) toast(`${failed} 个文件导入失败 · ${failure}`, 7500);
  else toast(`已导入 ${files.length} 个素材`, 1800);
}
function centerPoint() {
  if (narrow.matches) fold(true);
  const { x, y } = workspace();
  const anchor = point(x, y);
  // Stagger repeated toolbar inserts without changing explicit drop positions.
  if (selected && Math.abs(selected.item.x + 130 - anchor.x) < 120 && Math.abs(selected.item.y + 80 - anchor.y) < 120) {
    anchor.x = selected.item.x + 166;
    anchor.y = selected.item.y + 116;
  }
  return anchor;
}
async function newNote(anchor = centerPoint()) {
  try {
    const response = await request('api/notes', json('POST', { text: '', x: anchor.x - 130, y: anchor.y - 80 }));
    const entry = addItem(await response.json());
    refreshSearch();
    setHand(false);
    select(entry);
    entry.body.focus({ preventScroll: true });
  } catch (error) { toast(error.message); }
}
for (const button of document.querySelectorAll('[data-import]')) button.onclick = () => $('files').click();
for (const button of document.querySelectorAll('[data-new]')) button.onclick = () => newNote();
$('files').onchange = event => {
  const files = Array.from(event.target.files);
  event.target.value = '';
  importFiles(files, centerPoint());
};
window.addEventListener('dragover', event => {
  event.preventDefault();
  if (!event.dataTransfer.types.includes('Files')) return;
  event.dataTransfer.dropEffect = 'copy';
  $('drop').hidden = false;
});
window.addEventListener('dragleave', event => { if (!event.relatedTarget) $('drop').hidden = true; });
window.addEventListener('drop', event => {
  event.preventDefault();
  $('drop').hidden = true;
  const anchor = canvas.contains(event.target) ? point(event.clientX, event.clientY) : centerPoint();
  importFiles(Array.from(event.dataTransfer.files), anchor);
});

let hand = false, space = false, gesture = null;
const touches = new Map();
function setHand(active) {
  hand = active;
  $('select').setAttribute('aria-pressed', !hand);
  $('hand').setAttribute('aria-pressed', hand);
  canvas.classList.toggle('hand', hand || space);
}
$('select').onclick = () => setHand(false);
$('hand').onclick = () => setHand(true);
function targetEntry(target) {
  const card = target.closest('.card');
  return card && entries.get(Number(card.dataset.id));
}
function pinch() {
  const [a, b] = touches.values();
  return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, distance: Math.max(1, Math.hypot(a.x - b.x, a.y - b.y)) };
}
function finishGesture() {
  if (gesture?.changed) {
    change(gesture.entry, 0);
    if (gesture.entry.model) drawModel(gesture.entry);
  }
  gesture = null;
  canvas.classList.remove('moving', 'sizing');
}
canvas.onpointerdown = event => {
  if (event.button !== 0 && event.button !== 1) return;
  const { target, pointerId, clientX: x, clientY: y } = event;
  const pan = hand || space || event.button === 1;
  const entry = targetEntry(target);
  if (target.matches('textarea') && !pan && !touches.size) return;
  event.preventDefault();
  if (event.pointerType === 'touch') {
    if (touches.size >= 2) return;
    touches.set(pointerId, { x, y });
  }
  if (touches.size === 2) {
    finishGesture();
    const p = pinch();
    gesture = { mode: 'pinch', anchor: point(p.x, p.y), ratio: view.zoom / p.distance };
    target.setPointerCapture(pointerId);
    return;
  }
  if (gesture) return;
  document.activeElement.blur();
  target.setPointerCapture(pointerId);
  if (!pan) select(entry);
  let mode = 'pan';
  if (!pan && entry) {
    if (target.closest('.resize')) mode = 'size';
    else if (entry.model?.surface === target) mode = 'orbit';
    else mode = 'move';
  }
  const base = mode === 'pan' ? view : entry.item;
  gesture = { pointerId, x, y, mode, entry, left: base.x, top: base.y, width: base.width,
    yaw: entry?.model?.yaw, pitch: entry?.model?.pitch };
  canvas.classList.add(mode === 'size' ? 'sizing' : 'moving');
};
canvas.onpointermove = event => {
  if (!gesture) return;
  const { pointerId, clientX: x, clientY: y } = event;
  const g = gesture;
  if (touches.has(pointerId)) touches.set(pointerId, { x, y });
  if (g.mode === 'pinch') {
    const p = pinch();
    return centerAt(g.anchor, g.ratio * p.distance, p);
  }
  if (pointerId !== g.pointerId) return;
  const dx = x - g.x, dy = y - g.y;
  const entry = g.entry;
  if (g.mode === 'pan') {
    view.x = g.left + dx;
    view.y = g.top + dy;
    paintView();
  } else if (g.mode === 'orbit') {
    const m = entry.model;
    m.yaw = g.yaw - dx * .012;
    m.pitch = clamp(g.pitch + dy * .012, -1.55, 1.55);
    if (!m.frame) m.frame = requestAnimationFrame(() => { m.frame = 0; drawModel(entry, true); });
  } else {
    if (g.mode === 'size') entry.item.width = clamp(g.width + dx / view.zoom, 80, 4096);
    else {
      entry.item.x = g.left + dx / view.zoom;
      entry.item.y = g.top + dy / view.zoom;
    }
    g.changed = true;
    position(entry);
  }
};
function pointerEnd(event) {
  touches.delete(event.pointerId);
  if (gesture?.mode === 'pinch' && touches.size === 1) {
    const [[pointerId, pos]] = touches;
    gesture = { mode: 'pan', pointerId, ...pos, left: view.x, top: view.y };
  } else if (gesture?.pointerId === event.pointerId) finishGesture();
}
canvas.onpointerup = canvas.onpointercancel = canvas.onlostpointercapture = pointerEnd;
canvas.ondblclick = event => {
  if (event.button !== 0 || hand || space) return;
  const entry = targetEntry(event.target);
  if (!entry) newNote(point(event.clientX, event.clientY));
  else if (entry.model?.surface === event.target) {
    entry.model.yaw = defaultYaw;
    entry.model.pitch = defaultPitch;
    drawModel(entry, true);
  }
};
window.addEventListener('keydown', event => {
  if (event.isComposing || $('confirmation').open || event.altKey || gesture) return;
  const key = event.key.toLowerCase();
  if (event.ctrlKey || event.metaKey) {
    if (key === 'k') {
      event.preventDefault();
      fold(false);
      search.focus();
      search.select();
    } else if (key === '0') {
      event.preventDefault();
      fitAll();
    }
    return;
  }
  if (event.target.matches('textarea,input')) {
    if (key === 'escape') event.target.blur();
    return;
  }
  if (event.repeat) return;
  if (key === ' ' && !event.target.matches('button,a')) {
    event.preventDefault();
    space = true;
    setHand(hand);
  }
  if (key === 'h' || key === 'v') setHand(key === 'h');
  if (key === 'n') newNote();
  if (key === 'escape') { select(null); setHand(false); }
  if (key === 'delete') confirmRemoval();
});
window.addEventListener('keyup', event => {
  if (event.key === ' ') { space = false; setHand(hand); }
});
window.addEventListener('blur', () => {
  touches.clear();
  finishGesture();
  space = false;
  setHand(hand);
});

async function start() {
  try {
    const response = await request('api/items');
    const items = await response.json();
    for (const item of items.sort((a, b) => a.id - b.id)) addItem(item);
    refreshSearch();
    $('empty').hidden = Boolean(entries.size);
    if (history.state?.view) paintView();
    else fitAll();
  } catch (error) { toast(`素材库加载失败：${error.message}`, 0); }
}
start();
