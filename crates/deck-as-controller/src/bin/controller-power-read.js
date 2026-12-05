// SharedJSContext Settings callback, CMsgClientSettings 24003/24004.
new Promise(resolve => {
    let handle, finished = false;
    const finish = value => {
        if (finished) return;
        finished = true;
        clearTimeout(timeout);
        setTimeout(() => handle?.unregister(), 0);
        resolve(value);
    };
    const timeout = setTimeout(() => finish(null), 1200);
    handle = SteamClient.Settings.RegisterForSettingsArrayChanges(buffer => {
        const bytes = new Uint8Array(buffer);
        if (!bytes.length || bytes.length > 1048576) return;
        let pos = 0, battery, ac;
        const varint = () => {
            let value = 0, scale = 1;
            for (let i = 0; i < 10 && pos < bytes.length; i++) {
                const b = bytes[pos++];
                value += (b & 127) * scale;
                if (!(b & 128)) return value;
                scale *= 128;
            }
            throw new Error("malformed varint");
        };
        try {
            while (pos < bytes.length) {
                const key = varint(), field = Math.floor(key / 8), wire = key % 8;
                if (wire === 0) {
                    const value = varint();
                    if (value <= 2147483647 && field === 24003) battery = value;
                    if (value <= 2147483647 && field === 24004) ac = value;
                } else if (wire === 1) pos += 8;
                else if (wire === 2) { const size = varint(); pos += size; }
                else if (wire === 5) pos += 4;
                else break;
                if (pos > bytes.length) return;
            }
            if (battery !== undefined && ac !== undefined) finish({ battery, ac });
        } catch { /* Await the next valid full settings snapshot. */ }
    });
})
