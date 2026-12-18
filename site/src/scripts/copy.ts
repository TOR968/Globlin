const RESET_AFTER_MS = 2000;

async function copyCommand(button: HTMLButtonElement): Promise<void> {
  const command = button.querySelector('code')?.textContent;
  const label = button.querySelector('.copy-label');
  if (!command || !label) {
    return;
  }
  await navigator.clipboard.writeText(command);
  label.textContent = 'Copied';
  setTimeout(() => {
    label.textContent = 'Copy';
  }, RESET_AFTER_MS);
}

document.querySelectorAll<HTMLButtonElement>('[data-copy]').forEach((button) => {
  button.addEventListener('click', () => {
    copyCommand(button).catch(() => {});
  });
});
