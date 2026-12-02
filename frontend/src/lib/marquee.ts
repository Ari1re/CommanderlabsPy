// `use:marquee` on a text element inside a clipped box: when the text is
// wider than the box it slowly scrolls to its end, pauses, and scrolls
// back, over and over. When it fits, it stays still. Re-measured when the
// box resizes or the text changes (a build's step updates every second).

export function marquee(node: HTMLElement) {
  const box = node.parentElement;
  if (!box) return {};
  let last = -1;

  function measure() {
    const over = Math.ceil(node.scrollWidth - box!.clientWidth);
    if (over === last) return;
    last = over;
    if (over > 4) {
      node.style.setProperty('--marquee-shift', `-${over}px`);
      // About 30 px a second, plus pauses at each end.
      node.style.setProperty('--marquee-time', `${Math.max(6, over / 30 + 4)}s`);
      node.classList.add('marquee-on');
    } else {
      node.classList.remove('marquee-on');
      node.style.removeProperty('--marquee-shift');
    }
  }

  const resize = new ResizeObserver(measure);
  resize.observe(box);
  resize.observe(node);
  const text = new MutationObserver(measure);
  text.observe(node, { childList: true, characterData: true, subtree: true });
  measure();

  return {
    destroy() {
      resize.disconnect();
      text.disconnect();
    },
  };
}
