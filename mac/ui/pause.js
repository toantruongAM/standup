const minutes = document.getElementById('minutes');
const error = document.getElementById('error');
// Start from the length used last time.
Promise.all([loadStrings(), invoke('get_custom_pause')]).then(([, last]) => {
  if (last) minutes.value = last;
  minutes.select();
});
document.getElementById('cancel').addEventListener('click', () => invoke('close_self'));
document.addEventListener('keydown', (event) => { if (event.key === 'Escape') invoke('close_self'); });
document.getElementById('form').addEventListener('submit', async (event) => {
  event.preventDefault();
  const value = Math.round(Number(minutes.value));
  if (!numberOk(minutes) || value < 1) {
    error.textContent = t('pause.invalid');
    return;
  }
  try {
    await invoke('pause_custom', { minutes: value });
  } catch (message) {
    error.textContent = message;
  }
});
