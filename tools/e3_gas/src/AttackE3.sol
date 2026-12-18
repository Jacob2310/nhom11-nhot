// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

interface IWETH9 {
    function deposit() external payable;
    function approve(address guy, uint256 wad) external returns (bool);
    function transfer(address dst, uint256 wad) external returns (bool);
    function transferFrom(address src, address dst, uint256 wad) external returns (bool);
}

contract Holder {
    constructor(address token, address spender) {
        IWETH9(token).approve(spender, type(uint256).max);
    }
}

contract AttackE3 {
    address public constant WETH = 0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2;
    bytes32 public immutable HOLDER_INIT_CODE_HASH;

    constructor() {
        HOLDER_INIT_CODE_HASH = keccak256(
            abi.encodePacked(type(Holder).creationCode, abi.encode(WETH, address(this)))
        );
    }

    function predictHolder(uint256 salt) public view returns (address) {
        return address(
            uint160(
                uint256(
                    keccak256(
                        abi.encodePacked(bytes1(0xff), address(this), bytes32(salt), HOLDER_INIT_CODE_HASH)
                    )
                )
            )
        );
    }

    function setupHolders(uint256 saltStart, uint256 count) external payable {
        if (msg.value > 0) {
            IWETH9(WETH).deposit{value: msg.value}();
        }
        IWETH9 weth = IWETH9(WETH);
        for (uint256 i = 0; i < count; ++i) {
            Holder h = new Holder{salt: bytes32(saltStart + i)}(WETH, address(this));
            require(weth.transfer(address(h), 1000), "fund failed");
        }
    }

    /// @notice Execute `pairCount` ERC-20 transferFrom calls across disjoint CREATE2 holder pairs
    /// derived purely in memory (zero contract-storage SLOAD overhead).
    function attackBatchCreate2(uint256 saltStart, uint256 pairCount) external {
        IWETH9 weth = IWETH9(WETH);
        bytes32 initHash = HOLDER_INIT_CODE_HASH;
        address selfAddr = address(this);
        for (uint256 p = 0; p < pairCount; ++p) {
            uint256 s0 = saltStart + 2 * p;
            uint256 s1 = s0 + 1;
            address src = address(uint160(uint256(keccak256(abi.encodePacked(bytes1(0xff), selfAddr, bytes32(s0), initHash)))));
            address dst = address(uint160(uint256(keccak256(abi.encodePacked(bytes1(0xff), selfAddr, bytes32(s1), initHash)))));
            require(weth.transferFrom(src, dst, 1), "tf failed");
        }
    }
}
