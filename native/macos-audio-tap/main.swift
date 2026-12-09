// finalclues-audio-tap: captures system audio on macOS 14.2+ with a Core Audio
// process tap and writes 16 kHz mono signed 16-bit little-endian PCM to stdout.
//
// Contract (see docs/protocol.md, "Capture helper"):
//   stdout  raw PCM only
//   stderr  diagnostics
//   exit 0  stopped (SIGTERM, SIGINT or stdin closed)
//   exit 2  tap could not be created (usually System Audio Recording permission)
//   exit 1  any other failure
//
// Flags:
//   --probe <seconds>   do not write PCM; log the loudness once a second, then exit
//   --disclaim          re-launch as its own responsible process (opt-in)
//   --mic               capture the default microphone instead of system audio
//
// Why the optional re-launch: macOS asks the *responsible* process for System Audio
// Recording permission. When spawned from Python under Electron or a terminal,
// that would be the terminal or Electron app, which has no usage description.
// Re-launching with responsibility disclaimed makes this binary (with its own
// embedded Info.plist) the one macOS asks about.

import AVFoundation
import AudioToolbox
import CoreAudio
import Darwin
import Foundation

setvbuf(stdout, nil, _IONBF, 0)
signal(SIGPIPE, SIG_IGN)

func log(_ message: String) {
    FileHandle.standardError.write(Data(("[audio-tap] " + message + "\n").utf8))
}

let arguments = CommandLine.arguments
var probeSeconds: Int? = nil
if let index = arguments.firstIndex(of: "--probe"), index + 1 < arguments.count {
    probeSeconds = Int(arguments[index + 1])
}

/// Blocks until stdin reaches EOF (the parent closed it or died).
func waitForStdinEOF() {
    var buffer = [UInt8](repeating: 0, count: 4096)
    while true {
        let n = read(STDIN_FILENO, &buffer, buffer.count)
        if n > 0 { continue }
        if n < 0 && errno == EINTR { continue }
        return
    }
}

// MARK: - Microphone permission (--mic-status, --mic-request)

func microphoneWord() -> String {
    switch AVCaptureDevice.authorizationStatus(for: .audio) {
    case .authorized: return "granted"
    case .notDetermined: return "not-asked"
    default: return "denied"
    }
}

if arguments.contains("--mic-status") {
    print(microphoneWord())
    exit(0)
}
if arguments.contains("--mic-request") {
    let answered = DispatchSemaphore(value: 0)
    AVCaptureDevice.requestAccess(for: .audio) { _ in answered.signal() }
    answered.wait()
    print(microphoneWord())
    exit(0)
}

// MARK: - Re-launch with responsibility disclaimed

let disclaimedEnvKey = "FOXAI_TAP_DISCLAIMED"
var childPid: pid_t = 0

func forwardSignalToChild(_ sig: Int32) {
    if childPid > 0 { kill(childPid, SIGTERM) }
}

func runDisclaimedCopy() -> Int32? {
    typealias DisclaimFn = @convention(c) (UnsafeMutablePointer<posix_spawnattr_t?>, Int32) -> Int32
    let rtldDefault = UnsafeMutableRawPointer(bitPattern: -2)
    guard let symbol = dlsym(rtldDefault, "responsibility_spawnattrs_setdisclaim"),
          let executable = Bundle.main.executablePath else {
        return nil
    }
    let setDisclaim = unsafeBitCast(symbol, to: DisclaimFn.self)

    var attr: posix_spawnattr_t? = nil
    posix_spawnattr_init(&attr)
    defer { posix_spawnattr_destroy(&attr) }
    guard setDisclaim(&attr, 1) == 0 else { return nil }

    var env = ProcessInfo.processInfo.environment
    env[disclaimedEnvKey] = "1"
    let argv: [UnsafeMutablePointer<CChar>?] = arguments.map { strdup($0) } + [nil]
    let envp: [UnsafeMutablePointer<CChar>?] = env.map { strdup("\($0.key)=\($0.value)") } + [nil]
    defer {
        argv.forEach { free($0) }
        envp.forEach { free($0) }
    }

    var pid: pid_t = 0
    let rc = posix_spawn(&pid, executable, nil, &attr, argv, envp)
    guard rc == 0 else {
        log("re-launch failed (\(rc)); continuing in-process")
        return nil
    }
    childPid = pid
    signal(SIGTERM) { forwardSignalToChild($0) }
    signal(SIGINT) { forwardSignalToChild($0) }

    // If our parent goes away (stdin closes), stop the child too.
    Thread.detachNewThread {
        waitForStdinEOF()
        forwardSignalToChild(SIGTERM)
    }

    var status: Int32 = 0
    while waitpid(pid, &status, 0) == -1 && errno == EINTR {}
    if (status & 0x7f) == 0 { return (status >> 8) & 0xff }
    return 1
}

// Off by default: permission then belongs to the app that launched us
// (Electron.app in the app), which keeps working across helper rebuilds.
if ProcessInfo.processInfo.environment[disclaimedEnvKey] == nil && arguments.contains("--disclaim") {
    if let code = runDisclaimedCopy() { exit(code) }
}

// MARK: - Core Audio helpers

func address(_ selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress(
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
}

func defaultOutputDeviceUID() -> String? {
    var addr = address(kAudioHardwarePropertyDefaultSystemOutputDevice)
    var deviceID = AudioDeviceID(0)
    var size = UInt32(MemoryLayout<AudioDeviceID>.size)
    guard AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, &size, &deviceID) == noErr else {
        return nil
    }
    addr = address(kAudioDevicePropertyDeviceUID)
    var uid: Unmanaged<CFString>? = nil
    size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
    guard AudioObjectGetPropertyData(deviceID, &addr, 0, nil, &size, &uid) == noErr, let uid else {
        return nil
    }
    return uid.takeRetainedValue() as String
}

// MARK: - Microphone mode (--mic)
//
// Captures the default input device instead of system audio, same output
// format. Used (optionally) so the user can test voice by talking.

func runMicMode() -> Never {
    let semaphore = DispatchSemaphore(value: 0)
    var granted = false
    switch AVCaptureDevice.authorizationStatus(for: .audio) {
    case .authorized:
        granted = true
    case .notDetermined:
        AVCaptureDevice.requestAccess(for: .audio) { ok in
            granted = ok
            semaphore.signal()
        }
        semaphore.wait()
    default:
        granted = false
    }
    guard granted else {
        log("microphone access denied. Allow Microphone for this app in System Settings > Privacy & Security.")
        exit(2)
    }

    let engine = AVAudioEngine()
    let input = engine.inputNode
    let initialFormat = input.outputFormat(forBus: 0)
    guard initialFormat.sampleRate > 0, initialFormat.channelCount > 0 else {
        log("no usable microphone input")
        exit(1)
    }
    let target = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16_000, channels: 1, interleaved: true)!

    // The converter is built from each buffer's real format. Passing a fixed
    // format to installTap throws an uncatchable "format mismatch" exception
    // whenever the device format differs or changes (e.g. Bluetooth headphones
    // switching to call mode), so the tap uses the bus's own format (nil).
    var micConverter: AVAudioConverter?
    var converterFormat: AVAudioFormat?
    var micSumSquares: Double = 0
    var micSamples = 0

    func converter(for format: AVAudioFormat) -> AVAudioConverter? {
        if let existing = micConverter, let current = converterFormat, current == format {
            return existing
        }
        guard let made = AVAudioConverter(from: format, to: target) else {
            log("could not create a converter from \(format)")
            return nil
        }
        made.downmix = true
        micConverter = made
        converterFormat = format
        log("microphone format: \(format.sampleRate) Hz, \(format.channelCount) ch -> 16000 Hz mono s16le")
        return made
    }

    func installMicTap() {
        input.installTap(onBus: 0, bufferSize: 1024, format: nil) { buffer, _ in
            let format = buffer.format
            guard format.sampleRate > 0, let conv = converter(for: format) else { return }
            let capacity = AVAudioFrameCount(Double(buffer.frameLength) * 16_000 / format.sampleRate) + 64
            guard let out = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: capacity) else { return }
            var supplied = false
            var error: NSError?
            conv.convert(to: out, error: &error) { _, status in
                if supplied { status.pointee = .noDataNow; return nil }
                supplied = true
                status.pointee = .haveData
                return buffer
            }
            let frames = Int(out.frameLength)
            guard error == nil, frames > 0, let samples = out.int16ChannelData?[0] else { return }
            if probeSeconds != nil {
                for i in 0..<frames { let v = Double(samples[i]); micSumSquares += v * v }
                micSamples += frames
                return
            }
            var remaining = frames * 2
            var pointer = UnsafeRawPointer(samples)
            while remaining > 0 {
                let written = write(STDOUT_FILENO, pointer, remaining)
                if written < 0 {
                    if errno == EINTR { continue }
                    exit(0)  // reader went away
                }
                remaining -= written
                pointer += written
            }
        }
    }

    installMicTap()
    do {
        try engine.start()
    } catch {
        log("could not start the microphone: \(error.localizedDescription)")
        exit(1)
    }
    log("capturing microphone: \(initialFormat.sampleRate) Hz, \(initialFormat.channelCount) ch -> 16000 Hz mono s16le")

    // The input device changed (headphones plugged in, Bluetooth call mode):
    // the engine stops itself, so reinstall the tap and start again.
    let configObserver = NotificationCenter.default.addObserver(
        forName: .AVAudioEngineConfigurationChange, object: engine, queue: .main
    ) { _ in
        log("microphone device changed; restarting capture")
        input.removeTap(onBus: 0)
        micConverter = nil
        converterFormat = nil
        installMicTap()
        do {
            try engine.start()
        } catch {
            log("could not restart the microphone: \(error.localizedDescription)")
            exit(1)
        }
    }
    micObservers.append(configObserver)

    signal(SIGTERM, SIG_IGN)
    signal(SIGINT, SIG_IGN)
    for sig in [SIGTERM, SIGINT] {
        let source = DispatchSource.makeSignalSource(signal: sig, queue: .main)
        source.setEventHandler { engine.stop(); exit(0) }
        source.resume()
        micSignalSources.append(source)
    }
    Thread.detachNewThread {
        waitForStdinEOF()
        DispatchQueue.main.async { engine.stop(); exit(0) }
    }
    if let seconds = probeSeconds {
        var elapsed = 0
        let timer = DispatchSource.makeTimerSource(queue: .main)
        timer.schedule(deadline: .now() + 1, repeating: 1)
        timer.setEventHandler {
            elapsed += 1
            let rms = micSamples > 0 ? (micSumSquares / Double(micSamples)).squareRoot() : 0
            log("mic second \(elapsed): rms=\(Int(rms)) samples=\(micSamples)")
            micSumSquares = 0
            micSamples = 0
            if elapsed >= seconds { engine.stop(); exit(0) }
        }
        timer.resume()
        micSignalSources.append(timer)
    }
    dispatchMain()
}

var micSignalSources: [DispatchSourceProtocol] = []  // kept alive at top level
var micObservers: [NSObjectProtocol] = []  // kept alive at top level

if arguments.contains("--mic") {
    runMicMode()
}

// MARK: - Tap setup

var tapID = AudioObjectID(kAudioObjectUnknown)
var aggregateID = AudioObjectID(kAudioObjectUnknown)
var ioProcID: AudioDeviceIOProcID? = nil

func cleanupAndExit(_ code: Int32) -> Never {
    if aggregateID != kAudioObjectUnknown {
        if let ioProcID {
            AudioDeviceStop(aggregateID, ioProcID)
            AudioDeviceDestroyIOProcID(aggregateID, ioProcID)
        }
        AudioHardwareDestroyAggregateDevice(aggregateID)
    }
    if tapID != kAudioObjectUnknown {
        AudioHardwareDestroyProcessTap(tapID)
    }
    exit(code)
}

let tapDescription = CATapDescription(stereoGlobalTapButExcludeProcesses: [])
tapDescription.uuid = UUID()
tapDescription.name = "FinalClues system audio"
tapDescription.isPrivate = true
tapDescription.muteBehavior = .unmuted

var status = AudioHardwareCreateProcessTap(tapDescription, &tapID)
guard status == noErr, tapID != kAudioObjectUnknown else {
    log("could not create the system audio tap (OSStatus \(status)). Allow System Audio Recording for this app in System Settings > Privacy & Security.")
    exit(2)
}

var tapFormatAddress = address(kAudioTapPropertyFormat)
var tapASBD = AudioStreamBasicDescription()
var asbdSize = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
status = AudioObjectGetPropertyData(tapID, &tapFormatAddress, 0, nil, &asbdSize, &tapASBD)
guard status == noErr else {
    log("could not read the tap format (OSStatus \(status))")
    cleanupAndExit(1)
}

guard let outputUID = defaultOutputDeviceUID() else {
    log("no default output device")
    cleanupAndExit(1)
}

let aggregateDescription: [String: Any] = [
    kAudioAggregateDeviceNameKey: "FinalClues Tap",
    kAudioAggregateDeviceUIDKey: UUID().uuidString,
    kAudioAggregateDeviceMainSubDeviceKey: outputUID,
    kAudioAggregateDeviceIsPrivateKey: true,
    kAudioAggregateDeviceIsStackedKey: false,
    kAudioAggregateDeviceTapAutoStartKey: true,
    kAudioAggregateDeviceSubDeviceListKey: [[kAudioSubDeviceUIDKey: outputUID]],
    kAudioAggregateDeviceTapListKey: [[
        kAudioSubTapDriftCompensationKey: true,
        kAudioSubTapUIDKey: tapDescription.uuid.uuidString,
    ]],
]
status = AudioHardwareCreateAggregateDevice(aggregateDescription as CFDictionary, &aggregateID)
guard status == noErr else {
    log("could not create the aggregate device (OSStatus \(status))")
    cleanupAndExit(1)
}

// The tap reports its own rate, but buffers arrive at the aggregate device's
// rate (the output device's, e.g. 44.1 kHz). Use the device rate.
var rateAddress = address(kAudioDevicePropertyNominalSampleRate)
var deviceRate: Float64 = 0
var rateSize = UInt32(MemoryLayout<Float64>.size)
if AudioObjectGetPropertyData(aggregateID, &rateAddress, 0, nil, &rateSize, &deviceRate) == noErr, deviceRate > 0 {
    tapASBD.mSampleRate = deviceRate
}
guard var inputFormat = AVAudioFormat(streamDescription: &tapASBD) else {
    log("unsupported tap format")
    cleanupAndExit(1)
}

// MARK: - Conversion to 16 kHz mono Int16

let outputFormat = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16_000, channels: 1, interleaved: true)!
guard var converter = AVAudioConverter(from: inputFormat, to: outputFormat) else {
    log("could not create a converter from \(inputFormat)")
    cleanupAndExit(1)
}
converter.downmix = true

// The rate macOS reports can be stale: Bluetooth headphones drop to 16 kHz
// ("call mode") when any app opens their mic, while the device still claims
// 44.1 kHz. So measure the rate audio actually arrives at, and adapt.
let standardRates: [Double] = [8_000, 11_025, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 88_200, 96_000]
var measuredFrames: Double = 0
var measureStart: UInt64 = 0
var timebase = mach_timebase_info_data_t()
mach_timebase_info(&timebase)

func secondsSince(_ start: UInt64) -> Double {
    let elapsed = mach_absolute_time() - start
    return Double(elapsed) * Double(timebase.numer) / Double(timebase.denom) / 1e9
}

func checkActualRate(frames: AVAudioFrameCount) {
    if measureStart == 0 {
        measureStart = mach_absolute_time()
        measuredFrames = 0
        return  // the first callback only starts the clock
    }
    measuredFrames += Double(frames)
    let seconds = secondsSince(measureStart)
    guard seconds >= 0.5 else { return }
    let measured = measuredFrames / seconds
    measureStart = mach_absolute_time()
    measuredFrames = 0
    let snapped = standardRates.min(by: { abs($0 - measured) < abs($1 - measured) })!
    guard abs(snapped - inputFormat.sampleRate) / snapped > 0.03,
          abs(snapped - measured) / snapped < 0.08 else { return }
    var asbd = inputFormat.streamDescription.pointee
    asbd.mSampleRate = snapped
    guard let format = AVAudioFormat(streamDescription: &asbd),
          let newConverter = AVAudioConverter(from: format, to: outputFormat) else { return }
    newConverter.downmix = true
    log("audio arrives at \(Int(snapped)) Hz, not \(Int(inputFormat.sampleRate)) Hz; adapting")
    inputFormat = format
    converter = newConverter
}

var probeSumSquares: Double = 0
var probeCallbacks = 0
var probeInputBytes = 0
var probeSamples: Int = 0

func handle(_ inputData: UnsafePointer<AudioBufferList>) {
    if probeSeconds != nil {
        probeCallbacks += 1
        let list = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: inputData))
        for buffer in list { probeInputBytes += Int(buffer.mDataByteSize) }
    }
    guard let probe = AVAudioPCMBuffer(pcmFormat: inputFormat, bufferListNoCopy: inputData, deallocator: nil),
          probe.frameLength > 0 else { return }
    checkActualRate(frames: probe.frameLength)
    guard let input = AVAudioPCMBuffer(pcmFormat: inputFormat, bufferListNoCopy: inputData, deallocator: nil) else { return }
    let capacity = AVAudioFrameCount(Double(input.frameLength) * 16_000 / inputFormat.sampleRate) + 64
    guard let output = AVAudioPCMBuffer(pcmFormat: outputFormat, frameCapacity: capacity) else { return }

    var supplied = false
    var error: NSError?
    converter.convert(to: output, error: &error) { _, inputStatus in
        if supplied {
            inputStatus.pointee = .noDataNow
            return nil
        }
        supplied = true
        inputStatus.pointee = .haveData
        return input
    }
    if let error {
        log("conversion failed: \(error.localizedDescription)")
        return
    }
    let frames = Int(output.frameLength)
    guard frames > 0, let samples = output.int16ChannelData?[0] else { return }

    if probeSeconds != nil {
        for i in 0..<frames {
            let s = Double(samples[i])
            probeSumSquares += s * s
        }
        probeSamples += frames
        return
    }

    var remaining = frames * 2
    var pointer = UnsafeRawPointer(samples)
    while remaining > 0 {
        let written = write(STDOUT_FILENO, pointer, remaining)
        if written < 0 {
            if errno == EINTR { continue }
            DispatchQueue.main.async { cleanupAndExit(0) }  // reader went away
            return
        }
        remaining -= written
        pointer += written
    }
}

let ioQueue = DispatchQueue(label: "finalclues.audio-tap.io", qos: .userInteractive)
status = AudioDeviceCreateIOProcIDWithBlock(&ioProcID, aggregateID, ioQueue) { _, inputData, _, _, _ in
    handle(inputData)
}
guard status == noErr, let ioProcID else {
    log("could not create the IO proc (OSStatus \(status))")
    cleanupAndExit(1)
}
status = AudioDeviceStart(aggregateID, ioProcID)
guard status == noErr else {
    log("could not start capture (OSStatus \(status))")
    cleanupAndExit(1)
}
log("capturing system audio: \(inputFormat.sampleRate) Hz, \(inputFormat.channelCount) ch -> 16000 Hz mono s16le")

// MARK: - Lifecycle

signal(SIGTERM, SIG_IGN)
signal(SIGINT, SIG_IGN)
let termSource = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
termSource.setEventHandler { cleanupAndExit(0) }
termSource.resume()
let intSource = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
intSource.setEventHandler { cleanupAndExit(0) }
intSource.resume()

// Parent closed our stdin: it is gone, so stop.
Thread.detachNewThread {
    waitForStdinEOF()
    DispatchQueue.main.async { cleanupAndExit(0) }
}

var probeTimer: DispatchSourceTimer? = nil  // kept alive at top level
if let seconds = probeSeconds {
    var elapsed = 0
    let timer = DispatchSource.makeTimerSource(queue: ioQueue)
    probeTimer = timer
    timer.schedule(deadline: .now() + 1, repeating: 1)
    timer.setEventHandler {
        elapsed += 1
        let rms = probeSamples > 0 ? (probeSumSquares / Double(probeSamples)).squareRoot() : 0
        log("second \(elapsed): rms=\(Int(rms)) samples=\(probeSamples) callbacks=\(probeCallbacks) inputBytes=\(probeInputBytes)")
        probeCallbacks = 0
        probeInputBytes = 0
        probeSumSquares = 0
        probeSamples = 0
        if elapsed >= seconds { DispatchQueue.main.async { cleanupAndExit(0) } }
    }
    timer.resume()
}

dispatchMain()
