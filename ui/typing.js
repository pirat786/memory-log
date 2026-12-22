async function refreshDatabaseUsage() {
  const [total, free] = await invoke("database_usage");
  const mib = (bytes) => (bytes / 1048576).toLocaleString(I18N.locale, { maximumFractionDigits: 2 });
  $("databaseUsage").textContent = t("data.usage", { total: mib(total), free: mib(free) });
}

async function initTyping() {
  const toggle = $("layoutFixToggle");
  toggle.checked = await invoke("get_layout_fix");
  toggle.disabled = false;
  toggle.onchange = () => guarded(async () => {
    toggle.disabled = true;
    try {
      toggle.checked = await invoke("set_layout_fix", { enabled: toggle.checked });
    } catch (error) {
      toggle.checked = !toggle.checked;
      throw error;
    } finally {
      toggle.disabled = false;
    }
  });
  $("dataLicenses").ontoggle = async (e) => {
    if (e.target.open) $("typingLicense").textContent = await invoke("typing_license");
  };
  $("cleanupForm").onsubmit = (e) => {
    e.preventDefault();
    const select = $("cleanupGroup");
    const group = select.value;
    if (!window.confirm(t("data.confirm", { group: select.selectedOptions[0].textContent }))) return;
    guarded(async () => {
      if (group === "pins") localStorage.removeItem("pinnedClips");
      else await invoke("clear_data_group", { group });
      clipSearchHits = null;
      await Promise.all([refreshDatabaseUsage(), render()]);
      searchAll();
    });
  };
  await refreshDatabaseUsage();
}
