import Testing

@testable import Notvm

@Test func sharesAreOfTheProcessorsAndMemoryTheMachineHas() {
    let history = [Usage(cores: 1, memory: 1_073_741_824), Usage(cores: 2, memory: 2_147_483_648)]
    let shares = SparklineData.shares(of: history, cpus: 2, memoryBytes: 4 * 1_073_741_824)
    #expect(shares.cpu == [0.5, 1])
    #expect(shares.memory == [0.25, 0.5])
}

@Test func sharesStayBetweenZeroAndOne() {
    let shares = SparklineData.shares(of: [Usage(cores: 9, memory: .max)], cpus: 2, memoryBytes: 1)
    #expect(shares.cpu == [1])
    #expect(shares.memory == [1])
}

@Test func onlyTheLastSamplesAreKept() {
    let history = (0..<10).map { Usage(cores: Double($0), memory: 0) }
    let shares = SparklineData.shares(of: history, cpus: 10, memoryBytes: 1, limit: 3)
    #expect(shares.cpu == [0.7, 0.8, 0.9])
    #expect(SparklineData.shares(of: history, cpus: 1, memoryBytes: 1, limit: 0).cpu.isEmpty)
}

@Test func aShortHistoryGrowsFromTheRight() {
    let points = SparklineData.points([0, 1], capacity: 5)
    #expect(points.map(\.x) == [0.75, 1])
    #expect(points.map(\.y) == [1, 0])
}

@Test func aFullHistoryFillsTheWidthAndDropsTheOldest() {
    let points = SparklineData.points([1, 0.5, 0], capacity: 2)
    #expect(points.map(\.x) == [0, 1])
    #expect(points.map(\.y) == [0.5, 1])
    #expect(SparklineData.points([], capacity: 5).isEmpty)
}

@Test func theLineIsSpokenAsTheNewestShareOfEach() {
    #expect(SparklineData.spoken(cpu: [0.1, 0.5], memory: [0.9, 0.25]) == "Processor 50 percent, memory 25 percent")
    #expect(SparklineData.spoken(cpu: [3], memory: [-1]) == "Processor 100 percent, memory 0 percent")
    #expect(SparklineData.spoken(cpu: [], memory: []).isEmpty)
}
