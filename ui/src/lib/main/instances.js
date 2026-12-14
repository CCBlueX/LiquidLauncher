export function pollInstances(refresh) {
    const timer = setInterval(() => {
        if (!document.hidden) refresh();
    }, 3000);
    return () => clearInterval(timer);
}

export function selectedInstance(instances, selected) {
    if (!selected) return null;
    return instances.find(item =>
        (selected.pid != null && item.pid === selected.pid) ||
        (selected.id != null && item.id === selected.id)
    ) ?? null;
}
