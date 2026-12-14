import Darwin
import Foundation

// Putting a downloaded release where the running copy is, without ever leaving the Mac with no notvm or half of one.

/// Takes a release's disk image to a copy in place. Nothing on the image is run.
struct UpdateInstallation: Sendable {
    /// The copy being replaced.
    var app: URL
    var expected: AppExpectation
    /// A private folder, for the image to be mounted in.
    var workspace: URL
    var gatekeeper: @Sendable (URL) throws -> Void = { try Gatekeeper.assess($0) }
    /// What becomes of the old copy: the Trash, or gone where there is none.
    var dispose: @Sendable (URL) -> Void = { old in
        if (try? FileManager.default.trashItem(at: old, resultingItemURL: nil)) == nil {
            try? FileManager.default.removeItem(at: old)
        }
    }

    /// A checked copy of the new app, in a folder of its own on the same volume as the old one.
    struct Staged: Sendable {
        let app: URL
        /// The folder it is in, which goes once the copy is in place.
        let folder: URL
        /// What it was checked by, and puts it in place.
        let installation: UpdateInstallation

        func install() throws { try installation.install(self) }

        func discard() { try? FileManager.default.removeItem(at: folder) }
    }

    /// Check the image, and take a checked copy of the app out of it.
    func stage(_ image: URL) throws -> Staged {
        // The image first, so that nothing that is not ours is ever mounted.
        guard let ours = CodeSignature.requirement(team: expected.team, identifier: nil) else {
            throw UpdateError.wrongDeveloper
        }
        try CodeSignature.validate(image, requirement: ours)
        let mount = workspace.appendingPathComponent("mount")
        try FileManager.default.createDirectory(at: mount, withIntermediateDirectories: false,
                                                attributes: [.posixPermissions: 0o700])
        try DiskImage.mount(image, at: mount)
        defer { DiskImage.unmount(mount) }
        let found = mount.appendingPathComponent("notvm.app")
        try AppCheck.app(found, expected, gatekeeper: gatekeeper)
        // On the same volume as the old copy, so that exchanging the two is a rename and copies nothing.
        let folder = try FileManager.default.url(
            for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: app, create: true)
        let staged = folder.appendingPathComponent(app.lastPathComponent)
        do {
            try FileManager.default.copyItem(at: found, to: staged)
            // This copy is what goes in, so this is the one that has to pass.
            try AppCheck.app(staged, expected, gatekeeper: gatekeeper)
        } catch {
            try? FileManager.default.removeItem(at: folder)
            throw error
        }
        return Staged(app: staged, folder: folder, installation: self)
    }

    /// Put the staged copy in place of the old one, which is disposed of once the new one has been checked there.
    func install(_ staged: Staged) throws {
        let old: URL
        do {
            try AppCheck.replaceable(app, expected)
            old = try Swap.replace(app, with: staged.app) { new in
                // What Gatekeeper accepted, if the seal still holds where it now is.
                try CodeSignature.validate(
                    new, requirement: CodeSignature.requirement(team: expected.team, identifier: expected.identifier))
                try AppCheck.information(new, expected)
            }
        } catch {
            // When the old copy could not be put back, it is in the staging folder, which is then left alone.
            if case UpdateError.notRestored = error {} else { try? FileManager.default.removeItem(at: staged.folder) }
            throw error
        }
        dispose(old)
        try? FileManager.default.removeItem(at: staged.folder)
    }
}

enum Swap {
    /// Exchange two names on one volume in a single step, so there is never a moment without the app. The error is
    /// returned, not thrown, so that a volume that cannot do it is handled.
    static func exchange(_ a: URL, _ b: URL) -> Int32 {
        renamex_np(a.path, b.path, UInt32(RENAME_SWAP)) == 0 ? 0 : errno
    }

    /// Put `staged`, on the same volume, where `target` is, and say where the old copy now is. `check` is run on the new
    /// copy in its place; if it fails, or anything else does, the old one is put back.
    static func replace(
        _ target: URL, with staged: URL,
        exchange: (URL, URL) -> Int32 = Swap.exchange,
        move: (URL, URL) throws -> Void = { try FileManager.default.moveItem(at: $0, to: $1) },
        check: (URL) throws -> Void
    ) throws -> URL {
        func failure(_ error: any Error) -> any Error {
            error is UpdateError ? error : UpdateError.cannotInstall(error.localizedDescription)
        }
        switch exchange(staged, target) {
        case 0:
            do {
                try check(target)
            } catch {
                guard exchange(staged, target) == 0 else { throw UpdateError.notRestored(staged.path) }
                throw failure(error)
            }
            return staged
        case ENOTSUP, EINVAL:
            // A volume that cannot exchange two names: the old copy is moved aside, and the new one moved in.
            let aside = staged.deletingLastPathComponent().appendingPathComponent("previous.app")
            do { try move(target, aside) } catch { throw failure(error) }
            do {
                try move(staged, target)
                try check(target)
            } catch {
                // The new copy out of the way first, if it got that far.
                if FileManager.default.fileExists(atPath: target.path) { try? move(target, staged) }
                do { try move(aside, target) } catch { throw UpdateError.notRestored(aside.path) }
                throw failure(error)
            }
            return aside
        case let code:
            throw UpdateError.cannotInstall(String(cString: strerror(code)))
        }
    }
}

/// Opens the new copy once this one has gone, from a small shell that outlives the app.
enum Relaunch {
    /// Waits for the process `$1`, for ten minutes at most, then runs the rest as a command. Nothing is read as shell
    /// but this: paths come to it as words of their own.
    static let script = """
        pid=$1; shift
        n=0
        while kill -0 "$pid" 2>/dev/null; do
          n=$((n + 1))
          [ "$n" -gt 3000 ] && exit 0
          sleep 0.2
        done
        exec "$@"
        """

    static func open(_ app: URL) -> [String] { ["/usr/bin/open", "-n", app.path] }

    static func after(_ pid: pid_t, run command: [String]) throws -> Process {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/sh")
        process.arguments = ["-c", script, "notvm-relaunch", String(pid)] + command
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.run()
        return process
    }
}
