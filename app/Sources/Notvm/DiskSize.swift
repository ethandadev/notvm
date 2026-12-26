import Foundation

/// The size of a machine's disk, as the guest sees it.
///
/// The engine shows the larger of the raw file and the profile's `disk_bytes`, which is 500,107,862,016 where the
/// profile says nothing. A machine made with a size recorded is told that size, so the guest sees what was picked, and
/// more once the file is made bigger. One without (made before 1.0.0, or with a disk that was added as it is) is told
/// nothing, for good: a disk that shrinks under a system destroys what is on it.
extension Library {
    /// `machine` without its recorded size, and the list likewise, where an earlier version of notvm, which shows every
    /// disk as 500 GB at least, has run it since: that record would now take some of the drive away. It has where its
    /// last run was told no size, or where the file is longer than was ever made here. The length alone does not tell:
    /// Btrfs grows onto a larger drive without writing to the new part, and then does not open on a smaller one. That
    /// version leaves the launch record of a run that is over, and this one takes it away, so every machine is looked
    /// at as the list is read.
    func forgettingOutgrownSize(_ machine: Machine) -> Machine {
        guard let made = machine.diskBytes else { return machine }
        var found = stat()
        let outgrown = stat(machine.disk, &found) == 0 && UInt64(found.st_size) > max(made, machine.diskGrown ?? 0)
        let ranWithout = launchRecord(of: machine.id).map { $0.diskBytes == nil } == true
        guard outgrown || ranWithout else { return machine }
        if var listed = machines.first(where: { $0.id == machine.id }) {
            listed.diskBytes = nil
            update(listed)
        }
        var without = machine
        without.diskBytes = nil
        return without
    }

    /// The volume the library keeps its disks on.
    var diskVolume: DiskVolume { volume(of: disks) }

    /// The volume `folder` is on, without the room that disks still being made there have yet to take.
    func volume(of folder: URL) -> DiskVolume {
        var volume = volumeHolding(folder)
        guard !coming.isEmpty, let free = volume.free else { return volume }
        var there = folder.resolvingSymlinksInPath()
        while there.pathComponents.count > 1, !FileManager.default.fileExists(atPath: there.path) {
            there.deleteLastPathComponent()
        }
        var place = stat()
        guard stat(there.path, &place) == 0 else { return volume }
        let yet = coming.reduce(Int64(0)) { total, disk in
            var found = stat()
            guard stat(disk.key, &found) == 0, found.st_dev == place.st_dev else { return total }
            return total + max(0, Int64(clamping: disk.value) - Int64(found.st_blocks) * 512)
        }
        volume.free = max(0, free - yet)
        return volume
    }

    /// The size a new machine's disk gets when none is picked.
    var newDiskGigabytes: Int {
        DiskVolume.defaultGigabytes(
            setting: Settings.newDisk, chosen: (16...1024).contains(UserDefaults.standard.integer(forKey: Settings.disk)),
            on: diskVolume)
    }

    /// `lengthen` away from the main thread. Why it did not work, in words, or nil when it did.
    func lengthening(_ url: URL, to bytes: UInt64, on volume: DiskVolume) async -> String? {
        let lengthen = lengthenDisk
        return await Task.detached {
            do {
                try lengthen(url, bytes, volume.sparse)
                return nil
            } catch {
                return Library.saysFull(error) ? String(localized: "“\(volume.name)” has no room left.")
                    : error.localizedDescription
            }
        }.value
    }

    /// How long the files in the archive `file` are together, as `tar` lists them: a sparse one in full. Nil when it
    /// cannot be told, and the unpacking then says what is wrong.
    nonisolated static func unpackedSize(_ file: URL) async -> Int64? {
        guard let (status, listed, _) = await execute(URL(fileURLWithPath: "/usr/bin/tar"), ["-t", "-v", "-f", file.path]),
              status == 0 else { return nil }
        // Permissions, links, owner, group, size.
        return listed.split(separator: "\n").reduce(0) { total, line in
            let fields = line.split(separator: " ", maxSplits: 5)
            let size = fields.count > 4 ? Int64(fields[4]) ?? 0 : 0
            return Downloads.adding(total, max(0, size))
        }
    }

    /// A restore may bring back a shorter disk than was last made here. The record of that length comes down to the
    /// file's, so that an earlier version lengthening it again is still seen. It goes back up only as far as was once
    /// made here, when a restore brings the longer disk back.
    func lowerGrownSize(of machine: Machine) {
        var found = stat()
        guard var listed = machines.first(where: { $0.id == machine.id }), let made = listed.diskBytes,
              stat(listed.disk, &found) == 0 else { return }
        let most = max(listed.diskGrownMost ?? 0, listed.diskGrown ?? 0)
        let length = UInt64(found.st_size)
        // Never longer than made here: what is, is left to be seen as another's.
        guard most > 0, length <= most else { return }
        (listed.diskGrown, listed.diskGrownMost) = (length > made ? length : nil, most)
        update(listed)
    }
}

/// The volume a disk is to be made on.
struct DiskVolume: Equatable, Sendable {
    var name: String
    var format: String
    /// Whether a file takes room only as it is written to. APFS does that; HFS+ and ExFAT set all of it aside.
    var sparse: Bool
    var free: Int64?
    /// The longest a file may be there: 4 GB less a byte on FAT32.
    var largest: Int64?

    /// The volume `folder` is on, or will be on once it is made. What cannot be told reads as the startup disk would.
    static func holding(_ folder: URL) -> DiskVolume {
        var there = folder.resolvingSymlinksInPath()
        while there.pathComponents.count > 1, !FileManager.default.fileExists(atPath: there.path) {
            there.deleteLastPathComponent()
        }
        let values = try? there.resourceValues(forKeys: [
            .volumeSupportsSparseFilesKey, .volumeLocalizedNameKey, .volumeLocalizedFormatDescriptionKey,
            .volumeMaximumFileSizeKey,
        ])
        let free = Health.macFree(at: there.path)
        return DiskVolume(
            name: values?.volumeLocalizedName ?? "", format: values?.volumeLocalizedFormatDescription ?? "",
            sparse: values?.volumeSupportsSparseFiles ?? true, free: free,
            largest: values?.volumeMaximumFileSize.map(Int64.init))
    }

    /// Make the file at `url` `bytes` long. Without sparse files that takes time by the gigabyte, on HFS+ at once and on
    /// ExFAT at the first write near the end, which would be the machine's own and freeze it: so the last byte is
    /// written here.
    nonisolated static func lengthen(_ url: URL, to bytes: UInt64, sparse: Bool) throws {
        let file = try FileHandle(forWritingTo: url)
        defer { try? file.close() }
        try file.truncate(atOffset: bytes)
        if !sparse, bytes > 0 {
            try file.seek(toOffset: bytes - 1)
            try file.write(contentsOf: Data([0]))
            try file.synchronize()
        }
        try file.close()
    }

    /// The size a disk gets when none is picked: the setting, but where the whole disk is set aside at once only a
    /// size the person chose that fits, or else what earlier versions made, 64 GB, or less with 2 GB left over.
    static func defaultGigabytes(setting: Int, chosen: Bool, on volume: DiskVolume) -> Int {
        guard !volume.sparse, let free = volume.free else { return volume.sparse ? setting : min(setting, 64) }
        if chosen, Int64(setting) <= free >> 30 { return setting }
        let spare = max(0, free - DownloadRoom.spare) >> 30
        return max(16, min(64, Int(spare) / 16 * 16))
    }

    /// Why `bytes` more cannot be set aside here for a disk of `gigabytes`, or nil when they can.
    func refusal(_ gigabytes: Int, needing bytes: Int64? = nil) -> String? {
        if let largest, Int64(clamping: gigabytes) << 30 > largest {
            let most = (largest + 1) >> 30
            return String(localized: """
                A \(gigabytes) GB disk cannot be made on “\(name)”. This kind of drive (\(format)) holds no file larger \
                than \(most) GB.
                """)
        }
        guard !sparse, let free, bytes ?? Int64(clamping: gigabytes) << 30 > free else { return nil }
        let has = max(0, free >> 30)
        // With a copy of the disk or of an image: there may be no size to pick, and the disk alone may well fit.
        if let bytes, bytes > Int64(clamping: gigabytes) << 30 {
            let all = (bytes - 1) >> 30 + 1
            return String(localized: """
                A \(gigabytes) GB disk and the copy that goes with it need \(all) GB, and “\(name)” has \(has) GB free. \
                This kind of drive (\(format)) sets aside the whole of both at once. Free up room.
                """)
        }
        return String(localized: """
            A \(gigabytes) GB disk does not fit on “\(name)”, which has \(has) GB free. This kind of drive (\(format)) \
            sets aside the whole disk at once. Pick a smaller size, or free up room.
            """)
    }
}

extension Machine {
    /// The drive of notvm's own name that holds about so much, if Samsung made one: within a tenth, which is what
    /// `scripts/scorecard.sh` looks for. For any other size the drive keeps its usual name.
    nonisolated static func driveModel(for bytes: UInt64) -> String? {
        [("250GB", 250e9), ("500GB", 500e9), ("1TB", 1e12), ("2TB", 2e12)]
            .first { abs(Double(bytes) / $0.1 - 1) < 0.1 }
            .map { "Samsung SSD 970 EVO Plus \($0.0)" }
    }

    /// The hardware profile `notvm --profile` reads for this machine, or nil when it has nothing to say.
    var hardwareProfile: String? {
        let names = identity?.profile(seed: id)
        guard let diskBytes else { return names }
        var lines = names ?? ""
        // A name typed by hand counts over the one that fits.
        if Identity.clean(identity?.disk) == nil, let model = Self.driveModel(for: diskBytes) {
            lines += "disk_model = \"\(model)\"\n"
        }
        return lines + "disk_bytes = \(diskBytes)\n"
    }
}
