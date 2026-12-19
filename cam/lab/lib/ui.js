export const h = (value = '') => String(value ?? '').replace(/[&<>"']/g, (character) => ({
  '&':'&amp;', '<':'&lt;', '>':'&gt;', '"':'&quot;', "'":'&#39;',
})[character]);

export const tag = (text, variant) => `<span class="tag ${variant}">${h(text)}</span>`;
