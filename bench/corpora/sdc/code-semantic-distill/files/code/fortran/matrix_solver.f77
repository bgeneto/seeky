C     Solves linear systems with Gaussian elimination.
C     Resolve sistemas lineares por eliminação de Gauss.
      PROGRAM GAUSS_DRIVER
      REAL A, B, RESULT
      A = 0.0
      B = 1.0
      CALL GAUSS_STEP(A, B, RESULT)
      END

      SUBROUTINE GAUSS_STEP(A, B, RESULT)
      REAL A, B, RESULT
      INTEGER I
      RESULT = 0.0
      DO 10 I = 1, 120
      RESULT = RESULT + A * I + B
   10 CONTINUE
      END
