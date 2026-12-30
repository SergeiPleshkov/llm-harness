// The ComfyUI graphs that media-server offers, taken from ComfyUI's own templates (image_z_image_turbo,
// image_flux2_klein_image_edit_4b_distilled, video_wan2_2_14B_t2v / _i2v, 3d_pixal3d_trellis2_image_to_model,
// audio_ace_music_flash, audio_stable_audio_3_medium).
// build() returns the graph, the id of the node that writes the file, for a video that of the node
// that writes one of its frames, for music that of the node that tells its length, and the name of the model.

export const FILES = {
  text_encoders: ['qwen_3_4b.safetensors', 'umt5_xxl_fp8_e4m3fn_scaled.safetensors', 'qwen3vl_4b_int8_convrot.safetensors',
    'gemma4-12b-with-proj-ltx-2.5-comfy-int8-convrot.safetensors', 't5gemma_b_b_ul2.safetensors'],
  checkpoints: ['ace_music_v1_flash_int8_convrot.safetensors', 'stable_audio_3_small_sfx.safetensors', 'stable_audio_3_medium.safetensors'],
  vae: ['ae.safetensors', 'flux2-vae.safetensors', 'wan_2.1_vae.safetensors', 'trellis_2_shape_vae_bf16.safetensors', 'trellis_2_texture_vae_bf16.safetensors',
    'ltx-2.5-video-vae-bf16.safetensors', 'ltx-2.5-audio-vae-bf16.safetensors'],
  diffusion_models: ['z_image_turbo_bf16.safetensors', 'flux-2-klein-4b-fp8.safetensors', 'pixal3d_int8_convrot.safetensors', 'pixal3d_multiview_int8_convrot.safetensors',
    'wan2.2_t2v_high_noise_14B_fp8_scaled.safetensors', 'wan2.2_t2v_low_noise_14B_fp8_scaled.safetensors',
    'wan2.2_i2v_high_noise_14B_fp8_scaled.safetensors', 'wan2.2_i2v_low_noise_14B_fp8_scaled.safetensors',
    'flux3-image-klein-int8-convrot.safetensors', 'ltx-2.5-22b-distilled-transformer-comfy-int8-convrot.safetensors'],
  latent_upscale_models: ['ltx-2.5-latent-spatial-upscaler-x2-bf16-1.0.safetensors'],
  loras: ['wan2.2_t2v_lightx2v_4steps_lora_v1.1_high_noise.safetensors', 'wan2.2_t2v_lightx2v_4steps_lora_v1.1_low_noise.safetensors',
    'wan2.2_i2v_lightx2v_4steps_lora_v1_high_noise.safetensors', 'wan2.2_i2v_lightx2v_4steps_lora_v1_low_noise.safetensors'],
  clip_vision: ['dino_v3_L_naf_fp32.safetensors'],
  geometry_estimation: ['moge_2_vitl_normal_fp16.safetensors'],
  background_removal: ['birefnet.safetensors'],
};

// Collects nodes; add() returns a function that gives a link to one of the node's outputs.
function graph() {
  const nodes = {};
  let n = 0;
  const add = (class_type, inputs) => {
    const id = String(++n);
    nodes[id] = { class_type, inputs };
    const out = (slot = 0) => [id, slot];
    out.id = id;
    return out;
  };
  return { nodes, add };
}

// Multiple of 16, inside the limits of the model; the shape is kept when the area is too large.
export function fitSize(width, height, maxArea) {
  if (!(width >= 256 && height >= 256 && width <= 4096 && height <= 4096)) throw new Error('the size must be between 256 and 4096');
  const k = Math.min(1, Math.sqrt(maxArea / (width * height)));
  return [width, height].map((v) => Math.max(256, Math.floor((v * k) / 16) * 16));
}

function image({ prompt, seed, width = 1024, height = 1024 }) {
  const { nodes, add } = graph();
  const [w, h] = fitSize(width, height, 2048 * 2048);
  const clip = add('CLIPLoader', { clip_name: 'qwen_3_4b.safetensors', type: 'lumina2', device: 'default' });
  const vae = add('VAELoader', { vae_name: 'ae.safetensors' });
  const unet = add('UNETLoader', { unet_name: 'z_image_turbo_bf16.safetensors', weight_dtype: 'default' });
  const model = add('ModelSamplingAuraFlow', { model: unet(), shift: 3 });
  const positive = add('CLIPTextEncode', { text: prompt, clip: clip() });
  const negative = add('ConditioningZeroOut', { conditioning: positive() });
  const latent = add('EmptySD3LatentImage', { width: w, height: h, batch_size: 1 });
  const samples = add('KSampler', { model: model(), seed, steps: 8, cfg: 1, sampler_name: 'res_multistep', scheduler: 'simple',
    positive: positive(), negative: negative(), latent_image: latent(), denoise: 1 });
  const pixels = add('VAEDecode', { samples: samples(), vae: vae() });
  const save = add('SaveImage', { images: pixels(), filename_prefix: 'image' });
  return { nodes, save, model: 'Z-Image-Turbo' };
}

function edit({ prompt, seed }, images) {
  const { nodes, add } = graph();
  const clip = add('CLIPLoader', { clip_name: 'qwen_3_4b.safetensors', type: 'flux2', device: 'default' });
  const vae = add('VAELoader', { vae_name: 'flux2-vae.safetensors' });
  const unet = add('UNETLoader', { unet_name: 'flux-2-klein-4b-fp8.safetensors', weight_dtype: 'default' });
  const text = add('CLIPTextEncode', { text: prompt, clip: clip() });
  let positive = text, negative = add('ConditioningZeroOut', { conditioning: text() }), size;
  for (const name of images) {
    const scaled = add('ImageScaleToTotalPixels', { image: add('LoadImage', { image: name })(), upscale_method: 'area', megapixels: 1, resolution_steps: 16 });
    size ??= add('GetImageSize', { image: scaled() }); // the result has the shape of the first picture
    const latent = add('VAEEncode', { pixels: scaled(), vae: vae() });
    positive = add('ReferenceLatent', { conditioning: positive(), latent: latent() });
    negative = add('ReferenceLatent', { conditioning: negative(), latent: latent() });
  }
  const samples = add('SamplerCustomAdvanced', {
    noise: add('RandomNoise', { noise_seed: seed })(),
    guider: add('CFGGuider', { model: unet(), positive: positive(), negative: negative(), cfg: 1 })(),
    sampler: add('KSamplerSelect', { sampler_name: 'euler' })(),
    sigmas: add('Flux2Scheduler', { steps: 4, width: size(0), height: size(1) })(),
    latent_image: add('EmptyFlux2LatentImage', { width: size(0), height: size(1), batch_size: 1 })(),
  });
  const save = add('SaveImage', { images: add('VAEDecode', { samples: samples(), vae: vae() })(), filename_prefix: 'edit' });
  return { nodes, save, model: 'FLUX.2 Klein 4B' };
}

// The model's own negative prompt: overexposed, static, blurry, subtitles, low quality, deformed hands and faces, ...
const WAN_NEGATIVE = '色调艳丽，过曝，静态，细节模糊不清，字幕，风格，作品，画作，画面，静止，整体发灰，最差质量，低质量，JPEG压缩残留，丑陋的，残缺的，多余的手指，画得不好的手部，画得不好的脸部，畸形的，毁容的，形态畸形的肢体，手指融合，静止不动的画面，杂乱的背景，三条腿，背景人很多，倒着走，裸露，NSFW';
const VIDEO_AREA = 1280 * 720;

function video({ prompt, seed, width = 1280, height = 720, seconds = 5 }, images) {
  if (!(seconds >= 1 && seconds <= 5)) throw new Error('a video is 1 to 5 seconds long');
  const { nodes, add } = graph();
  const fps = 16, length = Math.round(seconds * fps / 4) * 4 + 1, start = images[0], v = start ? 'i2v' : 't2v';
  const clip = add('CLIPLoader', { clip_name: 'umt5_xxl_fp8_e4m3fn_scaled.safetensors', type: 'wan', device: 'default' });
  const vae = add('VAELoader', { vae_name: 'wan_2.1_vae.safetensors' });
  const expert = (noise) => {
    const unet = add('UNETLoader', { unet_name: `wan2.2_${v}_${noise}_noise_14B_fp8_scaled.safetensors`, weight_dtype: 'default' });
    const lora = add('LoraLoaderModelOnly', { model: unet(), lora_name: `wan2.2_${v}_lightx2v_4steps_lora_${start ? 'v1' : 'v1.1'}_${noise}_noise.safetensors`, strength_model: 1 });
    return add('ModelSamplingSD3', { model: lora(), shift: 5 });
  };
  const high = expert('high'), low = expert('low');
  let positive = add('CLIPTextEncode', { text: prompt, clip: clip() })();
  let negative = add('CLIPTextEncode', { text: WAN_NEGATIVE, clip: clip() })();
  let latent;
  if (start) {
    // the video takes the shape of its first frame
    const frame = add('ImageScaleToTotalPixels', { image: add('LoadImage', { image: start })(), upscale_method: 'area', megapixels: VIDEO_AREA / 1048576, resolution_steps: 16 });
    const size = add('GetImageSize', { image: frame() });
    const i2v = add('WanImageToVideo', { positive, negative, vae: vae(), width: size(0), height: size(1), length, batch_size: 1, start_image: frame() });
    positive = i2v(0); negative = i2v(1); latent = i2v(2);
  } else {
    const [w, h] = fitSize(width, height, VIDEO_AREA);
    latent = add('EmptyHunyuanLatentVideo', { width: w, height: h, length, batch_size: 1 })();
  }
  const common = { steps: 4, cfg: 1, sampler_name: 'euler', scheduler: 'simple', positive, negative };
  const first = add('KSamplerAdvanced', { ...common, model: high(), add_noise: 'enable', noise_seed: seed, latent_image: latent,
    start_at_step: 0, end_at_step: 2, return_with_leftover_noise: 'enable' });
  const second = add('KSamplerAdvanced', { ...common, model: low(), add_noise: 'disable', noise_seed: 0, latent_image: first(),
    start_at_step: 2, end_at_step: 4, return_with_leftover_noise: 'disable' });
  const clipOut = add('CreateVideo', { images: add('VAEDecode', { samples: second(), vae: vae() })(), fps });
  const save = add('SaveVideo', { video: clipOut(), filename_prefix: 'video', format: 'mp4', 'format.codec': 'h264', 'format.codec.encoding': 'auto' });
  return { nodes, save, model: 'Wan 2.2 14B' };
}

// LTX-2.5: a short pass at half size, then the latent is doubled and refined; picture and sound come out together.
const LTX_FPS = 24;
function videoLtx({ prompt, seed, width = 1280, height = 704, seconds = 5 }, images) {
  if (!(seconds >= 1 && seconds <= 10)) throw new Error('a video is 1 to 10 seconds long');
  const { nodes, add } = graph();
  const length = Math.round(seconds * LTX_FPS / 8) * 8 + 1;
  const clip = add('CLIPLoader', { clip_name: 'gemma4-12b-with-proj-ltx-2.5-comfy-int8-convrot.safetensors', type: 'ltxv', device: 'default' });
  const vae = add('VAELoader', { vae_name: 'ltx-2.5-video-vae-bf16.safetensors' });
  const audioVae = add('VAELoader', { vae_name: 'ltx-2.5-audio-vae-bf16.safetensors' });
  const unet = add('UNETLoader', { unet_name: 'ltx-2.5-22b-distilled-transformer-comfy-int8-convrot.safetensors', weight_dtype: 'default' });
  const cond = add('LTXVConditioning', { frame_rate: LTX_FPS, positive: add('CLIPTextEncode', { text: prompt, clip: clip() })(),
    negative: add('CLIPTextEncode', { text: 'pc game, console game, video game, cartoon, childish, ugly', clip: clip() })() });
  const guider = add('LTXVDualCFGGuider', { model: unet(), positive: cond(0), negative: cond(1), video_cfg: 1, audio_cfg: 1 });
  const sampler = add('KSamplerSelect', { sampler_name: 'euler_ancestral' });
  const sample = (noise, sigmas, latent) => add('LTXVSeparateAVLatent', { av_latent: add('SamplerCustomAdvanced', { noise: add('RandomNoise', { noise_seed: noise })(),
    guider: guider(), sampler: sampler(), sigmas: add('ManualSigmas', { sigmas })(), latent_image: latent })() });

  // the sides are multiples of 64, because the first pass has half of them and the model works in blocks of 32
  let half, frame;
  if (images[0]) {
    const scaled = add('ImageScaleToTotalPixels', { image: add('LoadImage', { image: images[0] })(), upscale_method: 'area', megapixels: VIDEO_AREA / 1048576, resolution_steps: 64 });
    const size = add('GetImageSize', { image: scaled() });
    half = [0, 1].map((i) => add('ComfyMathExpression', { expression: 'a/2', 'values.a': size(i) })(1));
    frame = add('LTXVPreprocess', { image: scaled(), img_compression: 18 });
  } else half = fitSize(width, height, VIDEO_AREA).map((v) => Math.max(128, Math.round(v / 64) * 32));
  const start = (latent, strength) => (frame ? add('LTXVImgToVideoInplace', { vae: vae(), image: frame(), latent, strength, bypass: false })() : latent);

  const empty = add('EmptyLTXVLatentVideo', { width: half[0], height: half[1], length, batch_size: 1 });
  const silence = add('LTXVEmptyLatentAudio', { frames_number: length, frame_rate: LTX_FPS, batch_size: 1, audio_vae: audioVae() });
  const draft = sample(seed, '1.0, 0.99375, 0.9875, 0.98125, 0.975, 0.909375, 0.725, 0.421875, 0.0',
    add('LTXVConcatAVLatent', { video_latent: start(empty(), 0.7), audio_latent: silence() })());
  const larger = add('LTXVLatentUpsampler', { samples: draft(0), vae: vae(),
    upscale_model: add('LatentUpscaleModelLoader', { model_name: 'ltx-2.5-latent-spatial-upscaler-x2-bf16-1.0.safetensors' })() });
  const done = sample(seed + 1, '0.85, 0.7250, 0.4219, 0.0', add('LTXVConcatAVLatent', { video_latent: start(larger(), 1), audio_latent: draft(1) })());
  const frames = add('VAEDecodeTiled', { samples: done(0), vae: vae(), tile_size: 512, overlap: 64, temporal_size: 64, temporal_overlap: 16 });
  const clipOut = add('CreateVideo', { fps: LTX_FPS, audio: add('LTXVAudioVAEDecode', { samples: done(1), audio_vae: audioVae() })(),
    images: frames() });
  const save = add('SaveVideo', { video: clipOut(), filename_prefix: 'video', format: 'mp4', 'format.codec': 'h264', 'format.codec.encoding': 'auto' });
  const poster = add('SaveImage', { images: add('ImageFromBatch', { image: frames(), batch_index: Math.floor(length / 2), length: 1 })(), filename_prefix: 'poster' });
  return { nodes, save, poster, model: 'LTX-2.5' };
}

// FLUX 3 Klein makes and edits pictures. It wants a full description of the scene; the caller writes one, so its own prompt writer is not used.
const flux3Model = (add) => ({
  clip: add('CLIPLoader', { clip_name: 'qwen3vl_4b_int8_convrot.safetensors', type: 'flux3', device: 'default' }),
  vae: add('VAELoader', { vae_name: 'flux2-vae.safetensors' }),
  unet: add('UNETLoader', { unet_name: 'flux3-image-klein-int8-convrot.safetensors', weight_dtype: 'default' }),
});

function flux3Draw(add, { clip, vae, unet }, { prompt, seed, pictures, size }) {
  const text = add('CLIPTextEncode', { text: prompt, clip: clip() });
  let positive = text(), negative = add('ConditioningZeroOut', { conditioning: text() })(), latent;
  if (pictures.length) { // the result has the shape of the first picture
    const refs = add('ReferenceMultiLatent', { positive, negative, vae: vae(), resolution: 'resize', 'resolution.megapixels': 1,
      ...Object.fromEntries(pictures.map((p, i) => [`images.image${i}`, p])) });
    positive = refs(0); negative = refs(1); latent = refs(2);
  } else latent = add('EmptyFlux2LatentImage', { width: size[0], height: size[1], batch_size: 1 })();
  const samples = add('KSampler', { model: unet(), seed, steps: 16, cfg: 1, sampler_name: 'euler', scheduler: 'simple', positive, negative, latent_image: latent, denoise: 1 });
  return add('VAEDecode', { samples: samples(), vae: vae() })();
}

function flux3({ prompt, seed, width = 1024, height = 1024 }, images) {
  const { nodes, add } = graph();
  const pictures = images.map((image) => add('LoadImage', { image })());
  const save = add('SaveImage', { images: flux3Draw(add, flux3Model(add), { prompt, seed, pictures, size: fitSize(width, height, 2048 * 2048) }), filename_prefix: images.length ? 'edit' : 'image' });
  return { nodes, save, model: 'FLUX 3 Klein' };
}

// 3D from four pictures. Pixal3D normally guesses the back from one picture; four views show it. The views are drawn by an
// image model and can be wrong (a second face, a second handle), so somebody has to look at them first: gen views, then gen 3d.
const SIDES = ['front', 'left', 'back', 'right'];

// The four pictures on black, all in the same scale. Each view is first cut to the same height of the object; the frame
// that holds all four then cuts every one of them, since the edit model draws each view as large as it likes.
function sameScale(add, pictures) {
  const batch = add('BatchImagesNode', Object.fromEntries(pictures.map((p, i) => [`images.image${i}`, p])));
  const mask = add('RemoveBackground', { bg_removal_model: add('LoadBackgroundRemovalModel', { bg_removal_name: 'birefnet.safetensors' })(), image: batch(), resolution: 1024 });
  const cut = (images, masks, width, height) => add('ImageCropToMask', { images, masks, width, height, pad_factor: 1.1, grow_mask: 0, background: '#000000' });
  const wide = cut(batch(), mask(), 4096, 1024);
  const shapes = cut(add('EmptyImage', { width: 1024, height: 1024, batch_size: 4, color: 0xffffff })(), mask(), 4096, 1024);
  const shape = (i) => add('ImageToMask', { image: add('ImageFromBatch', { image: shapes(), batch_index: i, length: 1 })(), channel: 'red' })();
  let frame = shape(0);
  for (const i of [1, 2, 3]) frame = add('MaskComposite', { destination: frame, source: shape(i), x: 0, y: 0, operation: 'or' })();
  return add('ImageScale', { image: cut(wide(), frame, 4096, 4096)(), upscale_method: 'area', width: 1024, height: 1024, crop: 'disabled' });
}

// Four files: front, left, back, right.
function views({ seed, prompt, front }, images) {
  const { nodes, add } = graph();
  const what = prompt?.trim() || 'object', ahead = front?.trim() || 'front';
  const source = add('LoadImage', { image: images[0] });
  const mask = add('RemoveBackground', { bg_removal_model: add('LoadBackgroundRemovalModel', { bg_removal_name: 'birefnet.safetensors' })(), image: source(), resolution: 1024 });
  const square = add('ImageCropToMask', { images: source(), masks: mask(), width: 1024, height: 1024, pad_factor: 1.2, grow_mask: 0, background: '#d3d3d3' });
  const model = flux3Model(add);
  const drawn = [['front', `The ${ahead} faces the camera.`], ['left', `Exact side profile, the ${ahead} points to the left edge of the picture.`],
    ['back', `Seen from behind, the ${ahead} is hidden.`], ['right', `Exact side profile, the ${ahead} points to the right edge of the picture.`]].map(([side, detail]) =>
    flux3Draw(add, model, { seed, pictures: [square()], prompt: `Same ${what}, same design, materials and colours. Orthographic ${side} view at eye level, camera horizontal, no perspective, whole object centred and filling the frame, plain light grey background. ${detail}` }));
  const save = add('SaveImage', { images: sameScale(add, drawn)(), filename_prefix: 'view' });
  return { nodes, save, model: 'FLUX 3 Klein' };
}

function model3d({ seed }, images) {
  const single = images.length === 1;
  const { nodes, add } = graph();
  const eye = add('CLIPVisionLoader', { clip_name: 'dino_v3_L_naf_fp32.safetensors' });
  let look;
  if (single) {
    const picture = add('LoadImage', { image: images[0] });
    const mask = add('RemoveBackground', { bg_removal_model: add('LoadBackgroundRemovalModel', { bg_removal_name: 'birefnet.safetensors' })(), image: picture(), resolution: 1024 });
    const object = add('ImageCropToMask', { images: picture(), masks: mask(), width: 1024, height: 1024, pad_factor: 1.1, grow_mask: 0, background: '#000000' });
    const geometry = add('MoGeInference', { moge_model: add('LoadMoGeModel', { model_name: 'moge_2_vitl_normal_fp16.safetensors' })(), image: object(),
      resolution_level: 9, fov_x_degrees: 0, batch_size: 4, force_projection: true, apply_mask: true, refine_steps: 3 });
    const fov = add('MoGeGeometryToFOV', { moge_geometry: geometry(), axis: 'horizontal', unit: 'degrees' });
    look = add('Pixal3DConditioning', { clip_vision_model: eye(), image: object(), camera_angle_x: fov() });
  } else {
    const even = sameScale(add, images.map((image) => add('ResizeAndPadImage', { image: add('LoadImage', { image })(), target_width: 1024, target_height: 1024, padding_color: 'black', interpolation: 'area' })()));
    look = add('Pixal3DMultiViewConditioning', { clip_vision_model: eye(), fov: 20,
      ...Object.fromEntries(SIDES.map((side, i) => [side, add('ImageFromBatch', { image: even(), batch_index: i, length: 1 })()])) });
  }
  const unet = add('UNETLoader', { unet_name: single ? 'pixal3d_int8_convrot.safetensors' : 'pixal3d_multiview_int8_convrot.safetensors', weight_dtype: 'default' });
  const shapeVae = add('VAELoader', { vae_name: 'trellis_2_shape_vae_bf16.safetensors' });
  const textureVae = add('VAELoader', { vae_name: 'trellis_2_texture_vae_bf16.safetensors' });
  const guided = (from, multiplier) => add('RescaleCFG', { model: add('CFGOverride', { model: unet(), cfg: 1, start_percent: from, end_percent: 1 })(), multiplier });
  const sample = (model, cond, latent, steps, cfg, scheduler) => add('KSampler', { model, seed, steps, cfg, sampler_name: 'euler', scheduler,
    positive: cond(0), negative: cond(1), latent_image: latent, denoise: 1 });

  // rough structure -> shape -> finer shape -> colours
  const structure = sample(add('ModelSamplingSD3', { model: guided(0.667, 0.7)(), shift: 5 })(), look, add('EmptyTrellis2LatentStructure', { batch_size: 1 })(), 12, 7.5, 'normal');
  const voxel = add('VaeDecodeStructureTrellis2', { samples: structure(), vae: shapeVae(), resolution: '32' });
  const shapeModel = guided(0.769, 0.5);
  const shape = add('Trellis2ShapeStage', { positive: look(0), negative: look(1), voxel: voxel() });
  const coarse = sample(shapeModel(), shape, shape(2), 20, 7.5, 'normal');
  const fine = add('Trellis2UpsampleStage', { positive: shape(0), negative: shape(1), shape_latent: coarse(), vae: shapeVae(), target_resolution: 1536 });
  const detailed = sample(shapeModel(), fine, fine(2), 12, 7.5, 'simple');
  const colour = add('Trellis2TextureStage', { positive: fine(0), negative: fine(1), shape_latent: detailed() });
  const coloured = sample(unet(), colour, colour(2), 12, 1, 'normal');
  const raw = add('VaeDecodeShapeTrellis', { samples: detailed(), vae: shapeVae() });
  const colours = add('VaeDecodeTextureTrellis', { samples: coloured(), vae: textureVae(), shape_subdivides: raw(1) });

  // a clean closed mesh with fewer faces, then textures baked from the detailed one
  const solid = add('RemeshMesh', { mesh: raw(0), resolution: 768, sign_mode: 'solid', 'sign_mode.fill': 20, 'sign_mode.qef': false, band: 1, project_back: 0,
    fix_poles: false, smooth_iters: 20, drop_small_components: 0.01, precluster_max_verts: 20000000 });
  const light = add('DecimateMesh', { mesh: solid(), target_face_count: 200000, placement_mode: 'midpoint' });
  const mesh = add('UnwrapMesh', { mesh: add('MeshSmoothNormals', { mesh: light(), crease_angle: 180 })(), segmenter: 'pec', resolution: 2048, padding: 1, weld_distance: 0.0002 });
  const baked = add('BakeTextureFromVoxel', { mesh: mesh(), voxel_colors: colours(), texture_size: 2048, reference_mesh: raw(0) });
  const textured = add('ApplyTextureToMesh', { mesh: mesh(), base_color: baked(0), metallic: baked(1), roughness: baked(2),
    occlusion: add('BakeAmbientOcclusion', { low_poly: mesh(), high_poly: solid(), resolution: 1024, samples: 64, max_distance: 0.71, strength: 1, bias: 0.01 })(),
    normal_map: add('BakeNormalMapFromMesh', { low_poly: mesh(), high_poly: solid(), resolution: 2048, cage_distance: 0.05, ignore_backfaces: true })() });
  const file = add('MeshToFile3D', { mesh: add('MeshSmoothNormals', { mesh: textured(), crease_angle: 180 })() });
  const save = add('Save3DAdvanced', { model_3d: file(), filename_prefix: 'model', viewport_state: '', width: 1024, height: 1024 });
  return { nodes, save, model: 'Pixal3D' };
}

// ACE Music V1 Flash (https://acemusic.ai) writes a score first, then the song. The score is written for `seconds`, and the song
// gets a little more: with the same limit for both, some songs were cut off before their last note.
// Not much for a short piece, which may use all of it.
const toFinish = (seconds) => Math.min(15, seconds / 10);
// Short pieces stop at full volume all the same, so the end of each is faded out: multiplied by a ramp from 1 to 0, a file
// that media-server puts beside the pictures.
const FADE = 3;
export const RAMP = 'fade-out.wav';
export function ramp(rate = 48000) {
  const count = FADE * rate, wav = Buffer.alloc(44 + 2 * count);
  wav.write('RIFF', 0); wav.writeUInt32LE(36 + 2 * count, 4); wav.write('WAVEfmt ', 8); wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22); wav.writeUInt32LE(rate, 24); wav.writeUInt32LE(2 * rate, 28); wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34);
  wav.write('data', 36); wav.writeUInt32LE(2 * count, 40);
  for (let i = 0; i < count; i++) wav.writeInt16LE(Math.round(32767 * Math.cos(Math.PI / 2 * i / (count - 1)) ** 2), 44 + 2 * i);
  return wav;
}

function fadeOut(add, audio, length) {
  const before = add('ComfyMathExpression', { expression: `max(a-${FADE},0.1)`, 'values.a': length });
  const end = add('TrimAudioDuration', { audio, start_index: -FADE, duration: FADE });
  const quieter = add('AudioMerge', { audio1: end(), audio2: add('LoadAudio', { audio: RAMP })(), merge_method: 'multiply' });
  return add('AudioConcat', { audio1: add('TrimAudioDuration', { audio, start_index: 0, duration: before(0) })(), audio2: quieter(), direction: 'after' })();
}
const MOST_WORDS = 4000; // the model reads 4096 characters of the description and the lyrics together, with their headings
function music({ prompt, lyrics = '', seed, seconds = 180 }) {
  if (!(seconds >= 5 && seconds <= 600)) throw new Error('music is 5 to 600 seconds long');
  if (typeof lyrics !== 'string') throw new Error('the lyrics must be text');
  if ([...prompt].length + [...lyrics].length > MOST_WORDS) throw new Error(`the description and the lyrics together are longer than ${MOST_WORDS} characters`);
  const { nodes, add } = graph();
  const all = add('CheckpointLoaderSimple', { ckpt_name: 'ace_music_v1_flash_int8_convrot.safetensors' });
  const song = { clip: all(1), caption: prompt, lyrics, duration: seconds, seed, loop_depth: 2 };
  const score = add('AceMusicFlashGenerateABC', { ...song, plan_mode: 'generate', max_abc_tokens: 8192 });
  const text = add('TextEncodeAceMusicFlash', { ...song, duration: Math.min(seconds + toFinish(seconds), 600), use_abc: false, plan_mode: 'use supplied plan', 'plan_mode.plan': score(1), abc: score(0) });
  const samples = add('KSampler', { model: all(0), seed, steps: 15, cfg: 1, sampler_name: 'ab3', scheduler: 'simple', positive: text(0),
    negative: add('ConditioningZeroOut', { conditioning: text(0) })(), latent_image: add('EmptyAceMusicFlashLatentAudio', { seconds: text(1), batch_size: 1 })(), denoise: 1 });
  const save = saveSound(add, fadeOut(add, listen(add, samples(), all(2)), text(1)), 'music');
  const length = add('PreviewAny', { source: text(1) });
  return { nodes, save, length, model: 'ACE Music V1 Flash' };
}

// Both models go up to 1.5 dB over full scale, which would be cut off in the file.
const listen = (add, samples, vae) => add('AudioAdjustVolume', { audio: add('VAEDecodeAudio', { samples, vae })(), volume: -2 })();
const saveSound = (add, audio, filename_prefix) => add('SaveAudioAdvanced', { audio, filename_prefix, format: 'mp3', 'format.quality': 'V0' });

// Stable Audio 3: noises, voices of nature and machines, ambience. Its training texts end with the length.
const sound = (file, model) => ({ prompt, seed, seconds = 5 }) => {
  if (!(seconds >= 1 && seconds <= 120)) throw new Error('a sound is 1 to 120 seconds long');
  const { nodes, add } = graph();
  const all = add('CheckpointLoaderSimple', { ckpt_name: file });
  const clip = add('CLIPLoader', { clip_name: 't5gemma_b_b_ul2.safetensors', type: 'stable_audio', device: 'default' });
  const text = (words) => add('CLIPTextEncode', { text: words, clip: clip() })();
  const samples = add('KSampler', { model: all(0), seed, steps: 8, cfg: 1, sampler_name: 'lcm', scheduler: 'simple',
    positive: text(`${prompt.trim().replace(/\.$/, '')}. Length: ${Math.round(seconds)} seconds`), negative: text(''),
    latent_image: add('EmptyLatentAudio', { seconds, batch_size: 1 })(), denoise: 1 });
  const save = saveSound(add, listen(add, samples(), all(2)), 'sound');
  return { nodes, save, model };
};

const KINDS = {
  image: { make: flux3, other: { zimage: image }, images: [0, 0], prompt: true },
  edit: { make: edit, other: { flux3 }, images: [1, 2], prompt: true },
  video: { make: videoLtx, other: { wan: video }, images: [0, 1], prompt: true },
  views: { make: views, images: [1, 1], prompt: false },
  '3d': { make: model3d, images: [1, 4], prompt: false },
  music: { make: music, images: [0, 0], prompt: true },
  sound: { make: sound('stable_audio_3_medium.safetensors', 'Stable Audio 3 Medium'), images: [0, 0], prompt: true,
    other: { small: sound('stable_audio_3_small_sfx.safetensors', 'Stable Audio 3 Small SFX') } },
};

export function build(kind, params, images) {
  const k = Object.hasOwn(KINDS, kind) ? KINDS[kind] : null;
  if (!k) throw new Error(`unknown kind: ${kind}`);
  if (k.prompt && !(typeof params.prompt === 'string' && params.prompt.trim())) throw new Error('the prompt is empty');
  if (images.length < k.images[0] || images.length > k.images[1]) throw new Error(`${kind} takes ${k.images.join(' to ')} pictures, got ${images.length}`);
  if (kind === '3d' && ![1, 4].includes(images.length)) throw new Error('3d takes one picture, or four: front, left, back and right');
  const make = params.model === undefined ? k.make : Object.hasOwn(k.other ?? {}, params.model) && k.other[params.model];
  if (!make) throw new Error(`unknown model for ${kind}: ${params.model}`);
  const { nodes, save, poster, length, model } = make(params, images);
  return { graph: nodes, node: save.id, poster: poster?.id, length: length?.id, info: { model } };
}
