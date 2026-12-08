import Foundation
import Vision

let request = VNRecognizeTextRequest()
request.recognitionLevel = .fast
// Avoid waiting on GPU or Neural Engine initialization for small simulator screenshots.
for (stage, devices) in try request.supportedComputeStageDevices {
    if let cpu = devices.first(where: { if case .cpu = $0 { true } else { false } }) {
        request.setComputeDevice(cpu, for: stage)
    }
}
try VNImageRequestHandler(url: URL(fileURLWithPath: CommandLine.arguments[1])).perform([request])
for observation in request.results ?? [] {
    if let text = observation.topCandidates(1).first?.string { print(text) }
}
